//! A C ABI over amino-core, for hosts that run the core as a WebAssembly module without wasm-bindgen. The Go package
//! in `go/` runs it with wazero.
//!
//! # Calling convention
//!
//! Input goes through one buffer the module owns: the host calls [`amino_reserve`] for the address of at least that
//! many bytes, writes the input there, and passes its length to the next call. A call that returns data returns a
//! `u64` holding the address of the result in its high 32 bits and its length in the low 32 bits. The result is in a
//! second buffer the module owns and stays valid until the next call. Its first byte is 0 for success, followed by
//! the data, or 1 for an error, followed by the error.
//!
//! Data is binary. Integers are little-endian. A string is a `u32` length and its bytes, and a list is a `u32` count
//! and its items. An error is its code, its byte offset as an `i64` (-1 for none), and its message. A value is a tag
//! byte and its data: 0 null, 1 false, 2 true, 3 an `i64`, 4 an `f64` as its `u64` bits, 5 a string, 6 a list of
//! values, and 7 an object, a count of name and value pairs. Values the host writes may also be 8, a value with no
//! form in the JSON data model, which conforms to no type, and 9, a number as decimal text, read exactly; a string
//! that is not UTF-8 conforms to no type either (SPEC.md §8.1, §8.2).
//!
//! # Callbacks
//!
//! Custom type validators, function implementations, and custom operator implementations stay in the host. The
//! module imports two functions from the module `amino`. `call(engine, index, args, args_len) -> u32` runs callable
//! `index` of the engine the host numbered `engine` with the arguments at `args`, a list of values, and returns the
//! length of the reply, with the high bit set when the callable failed. `reply(address)` then copies the reply to
//! memory the module allocated. A validator's reply is the byte 1 to accept or 0 to reject. A function's or
//! operator's reply is its result as a value, which the core reads as a value of the declared type. A failed
//! callable's reply is its message.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use amino_core::eval::{FunctionImpl, OperatorImpl};
use amino_core::literal::Lit;
use amino_core::record::{Json, Number};
use amino_core::schema::Schema;
use amino_core::schema::parse::{Decl, FieldDecl, TypeExpr, TypeKind, parse_schema};
use amino_core::types::{Prim, Ty, Validator};
use amino_core::value::Value;
use amino_core::{
    Code, Compiled, Engine, EngineBuilder, Error, Fixity, LANGUAGE_VERSION, Mode, OperatorDef, Outcome, Preset,
    TreeNode,
};

#[cfg(all(not(target_feature = "atomics"), target_family = "wasm"))]
#[global_allocator]
static TALC: talc::wasm::WasmDynamicTalc = talc::wasm::new_wasm_dynamic_allocator();

/// The engines and compiled rules the host holds by number.
#[derive(Default)]
struct Objects {
    engines: Slots<Engine>,
    rules: Slots<Rc<Compiled>>,
}

struct Slots<T> {
    items: Vec<Option<T>>,
    free: Vec<u32>,
}

impl<T> Default for Slots<T> {
    fn default() -> Self {
        Slots { items: Vec::new(), free: Vec::new() }
    }
}

impl<T: Clone> Slots<T> {
    fn insert(&mut self, item: T) -> u32 {
        match self.free.pop() {
            Some(i) => {
                self.items[i as usize] = Some(item);
                i
            }
            None => {
                self.items.push(Some(item));
                (self.items.len() - 1) as u32
            }
        }
    }

    fn get(&self, i: u32) -> Result<T, Error> {
        self.items.get(i as usize).and_then(Option::clone).ok_or_else(|| config("no such object"))
    }

    fn remove(&mut self, i: u32) {
        if let Some(slot) = self.items.get_mut(i as usize)
            && slot.take().is_some()
        {
            self.free.push(i);
        }
    }
}

thread_local! {
    static INPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static OUTPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static OBJECTS: RefCell<Objects> = RefCell::new(Objects::default());
}

fn config(message: impl Into<String>) -> Error {
    Error::new(Code::Config, message)
}

/// Writes binary data in the format the module documentation describes.
#[derive(Default)]
struct Writer(Vec<u8>);

impl Writer {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }

    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }

    fn len(&mut self, n: usize) {
        self.u32(u32::try_from(n).unwrap_or(u32::MAX));
    }

    fn i64(&mut self, v: i64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }

    fn f64(&mut self, v: f64) {
        self.0.extend_from_slice(&v.to_bits().to_le_bytes());
    }

    fn str(&mut self, s: &str) {
        self.len(s.len());
        self.0.extend_from_slice(s.as_bytes());
    }

    fn strs(&mut self, items: &[String]) {
        self.len(items.len());
        for s in items {
            self.str(s);
        }
    }

    fn error(&mut self, e: &Error) {
        self.str(e.code.as_str());
        self.i64(e.offset.map_or(-1, |o| o as i64));
        self.str(&e.message);
    }

    fn lit(&mut self, l: &Lit) {
        match l {
            Lit::Int(i) => {
                self.u8(3);
                self.i64(*i);
            }
            Lit::Float(f) => {
                self.u8(4);
                self.f64(*f);
            }
            Lit::Str(s) => {
                self.u8(5);
                self.str(s);
            }
            Lit::Bool(b) => self.u8(if *b { 2 } else { 1 }),
            Lit::List(items) => {
                self.u8(6);
                self.len(items.len());
                for it in items {
                    self.lit(it);
                }
            }
        }
    }

    /// A value as the host sees it: a struct is an object with every field of its struct, null for a missing one.
    fn value(&mut self, schema: &Schema, v: Option<&Value>) {
        match v {
            None => self.u8(0),
            Some(Value::Int(i)) => {
                self.u8(3);
                self.i64(*i);
            }
            Some(Value::Float(f)) => {
                self.u8(4);
                self.f64(*f);
            }
            Some(Value::Str(s)) => {
                self.u8(5);
                self.str(s);
            }
            Some(Value::Bool(b)) => self.u8(if *b { 2 } else { 1 }),
            Some(Value::List(items)) => {
                self.u8(6);
                self.len(items.len());
                for it in items {
                    self.value(schema, it.as_ref());
                }
            }
            Some(Value::Struct(s, fields) | Value::Incomplete(s, fields)) => {
                self.u8(7);
                let st = schema.structs.get(*s);
                let names = st.map(|st| st.fields.as_slice()).unwrap_or_default();
                self.len(names.len().min(fields.len()));
                for (f, fv) in names.iter().zip(fields) {
                    self.str(&f.name);
                    self.value(schema, fv.as_ref());
                }
            }
        }
    }

    fn type_expr(&mut self, t: &TypeExpr) {
        match &t.kind {
            TypeKind::Name(n) => {
                self.u8(b'n');
                self.str(n);
            }
            TypeKind::List(elems) => {
                self.u8(b'l');
                self.len(elems.len());
                for e in elems {
                    self.type_expr(e);
                }
            }
        }
        self.u8(u8::from(t.optional));
    }

    fn field_decl(&mut self, f: &FieldDecl) {
        self.str(&f.name);
        self.type_expr(&f.ty);
        self.len(f.constraints.len());
        for c in &f.constraints {
            self.str(&c.key);
            self.lit(&c.value);
        }
    }

    fn tree_node(&mut self, n: &TreeNode) {
        let custom = |c: &Option<usize>| c.map_or(-1, |c| c as i64);
        match n {
            TreeNode::Literal { value, type_name } => {
                self.u8(b'L');
                self.lit(value);
                self.str(type_name);
            }
            TreeNode::Field { path, type_name } => {
                self.u8(b'F');
                self.str(path);
                self.str(type_name);
            }
            TreeNode::Call { name, args, type_name } => {
                self.u8(b'C');
                self.str(name);
                self.len(*args);
                self.str(type_name);
            }
            TreeNode::Prefix { token, custom: c, type_name } => {
                self.u8(b'P');
                self.str(token);
                self.i64(custom(c));
                self.str(type_name);
            }
            TreeNode::Infix { token, custom: c, type_name } => {
                self.u8(b'I');
                self.str(token);
                self.i64(custom(c));
                self.str(type_name);
            }
            TreeNode::Presence { negated } => {
                self.u8(b'N');
                self.u8(u8::from(*negated));
            }
        }
    }

    fn outcome(&mut self, o: &amino_core::Result<Outcome>) {
        match o {
            Ok(Outcome::Value(Value::Bool(b))) => self.u8(u8::from(*b)),
            Ok(Outcome::Value(Value::Int(i))) => {
                self.u8(2);
                self.i64(*i);
            }
            Ok(Outcome::Value(Value::Float(f))) => {
                self.u8(3);
                self.f64(*f);
            }
            Ok(Outcome::Value(Value::Str(s))) => {
                self.u8(4);
                self.str(s);
            }
            Ok(Outcome::Value(_)) => unreachable!("SPEC.md §7.6 rejects list and struct results"),
            Ok(Outcome::Unknown) => self.u8(5),
            Ok(Outcome::Error(m)) => {
                self.u8(6);
                self.str(m);
            }
            Err(e) => {
                self.u8(7);
                self.str(&e.message);
            }
        }
    }
}

/// Reads the binary input the module documentation describes.
struct Reader<'a> {
    data: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        if self.data.len() < n {
            return Err(config("malformed input"));
        }
        let (head, rest) = self.data.split_at(n);
        self.data = rest;
        Ok(head)
    }

    fn u8(&mut self) -> Result<u8, Error> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> Result<u32, Error> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn i32(&mut self) -> Result<i32, Error> {
        Ok(self.u32()? as i32)
    }

    fn bytes(&mut self) -> Result<&'a [u8], Error> {
        let n = self.u32()? as usize;
        self.take(n)
    }

    fn str(&mut self) -> Result<&'a str, Error> {
        std::str::from_utf8(self.bytes()?).map_err(|_| config("a name or token is not valid UTF-8"))
    }

    fn i64(&mut self) -> Result<i64, Error> {
        let b = self.take(8)?;
        Ok(i64::from_le_bytes(b.try_into().map_err(|_| config("malformed input"))?))
    }

    /// A value the host wrote, as a value in the JSON data model.
    fn json(&mut self, depth: usize) -> Result<Json, Error> {
        if depth > MAX_NESTING {
            return Err(config("a value is nested too deeply"));
        }
        Ok(match self.u8()? {
            0 => Json::Null,
            1 => Json::Bool(false),
            2 => Json::Bool(true),
            3 => Json::int(self.i64()?),
            4 => Json::float(f64::from_bits(self.i64()? as u64)),
            5 => match std::str::from_utf8(self.bytes()?) {
                Ok(s) => Json::Str(s.to_owned()),
                Err(_) => Json::NotScalar,
            },
            6 => {
                let n = self.u32()? as usize;
                let mut items = Vec::with_capacity(n.min(self.data.len()));
                for _ in 0..n {
                    items.push(self.json(depth + 1)?);
                }
                Json::Array(items)
            }
            7 => {
                let n = self.u32()? as usize;
                let mut entries = Vec::with_capacity(n.min(self.data.len()));
                for _ in 0..n {
                    let key = std::str::from_utf8(self.bytes()?).map(str::to_owned);
                    let value = self.json(depth + 1)?;
                    if let Ok(key) = key {
                        entries.push((key, value));
                    }
                }
                Json::Object(entries)
            }
            8 => Json::Opaque,
            9 => std::str::from_utf8(self.bytes()?).ok().and_then(decimal).map_or(Json::Opaque, Json::Number),
            _ => return Err(config("malformed value")),
        })
    }
}

/// How deeply the host may nest values. The Go package writes a container nested deeper than 128 levels as a value
/// with no JSON form, so it never reaches this.
const MAX_NESTING: usize = 200;

/// The exact value of decimal number text in JSON's number syntax (RFC 8259 §6).
fn decimal(text: &str) -> Option<Number> {
    let b = text.as_bytes();
    let mut i = usize::from(b.first() == Some(&b'-'));
    let digits = |i: &mut usize| {
        let start = *i;
        while b.get(*i).is_some_and(u8::is_ascii_digit) {
            *i += 1;
        }
        *i - start
    };
    let lead = i;
    if digits(&mut i) == 0 || (b[lead] == b'0' && i - lead > 1) {
        return None;
    }
    if b.get(i) == Some(&b'.') {
        i += 1;
        if digits(&mut i) == 0 {
            return None;
        }
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(b.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        if digits(&mut i) == 0 {
            return None;
        }
    }
    if i == b.len() { Number::parse(text) } else { None }
}

/// Runs a call: hands `f` the input the host wrote and a writer for the result, and returns the result's address
/// and length.
fn run(len: u32, f: impl FnOnce(&[u8], &mut Writer) -> Result<(), Error>) -> u64 {
    let input = INPUT.with(|i| std::mem::take(&mut *i.borrow_mut()));
    let mut out = Writer(OUTPUT.with(|o| std::mem::take(&mut *o.borrow_mut())));
    out.0.clear();
    out.u8(0);
    let data = input.get(..len as usize).unwrap_or_default();
    if let Err(e) = f(data, &mut out) {
        out.0.clear();
        out.u8(1);
        out.error(&e);
    }
    let packed = ((out.0.as_ptr() as usize as u64) << 32) | out.0.len() as u64;
    INPUT.with(|i| *i.borrow_mut() = input);
    OUTPUT.with(|o| *o.borrow_mut() = out.0);
    packed
}

fn engine(handle: u32) -> Result<Engine, Error> {
    OBJECTS.with(|o| o.borrow().engines.get(handle))
}

fn utf8(text: &[u8], code: Code, what: &str) -> Result<String, Error> {
    String::from_utf8(text.to_vec())
        .map_err(|e| Error::at(code, e.utf8_error().valid_up_to(), format!("{what} is not valid UTF-8")))
}

/// The address of an input buffer of at least `len` bytes, valid until the next call to this function.
#[unsafe(no_mangle)]
pub extern "C" fn amino_reserve(len: u32) -> *mut u8 {
    INPUT.with(|i| {
        let mut i = i.borrow_mut();
        i.resize(len as usize, 0);
        i.as_mut_ptr()
    })
}

/// The version of SPEC.md the core follows, as a string.
#[unsafe(no_mangle)]
pub extern "C" fn amino_language_version() -> u64 {
    run(0, |_, out| {
        out.str(LANGUAGE_VERSION);
        Ok(())
    })
}

/// Parses schema text without validating it. Returns its declarations: a list of a tag and its data, `f` and a
/// field, `s` and a struct name and a list of fields, or `u` and a function name, a list of parameter names and
/// types, and a result type. A field is a name, a type, and a list of constraint keys and literal values. A type is
/// `n` and a name, or `l` and a list of element types, then a byte that is 1 when the type is optional.
#[unsafe(no_mangle)]
pub extern "C" fn amino_parse_schema(len: u32) -> u64 {
    run(len, |input, out| {
        let text = utf8(input, Code::SchemaParse, "schema text")?;
        let decls = parse_schema(&text)?;
        out.len(decls.len());
        for d in &decls {
            match d {
                Decl::Field(f) => {
                    out.u8(b'f');
                    out.field_decl(f);
                }
                Decl::Struct(s) => {
                    out.u8(b's');
                    out.str(&s.name);
                    out.len(s.fields.len());
                    for f in &s.fields {
                        out.field_decl(f);
                    }
                }
                Decl::Func(f) => {
                    out.u8(b'u');
                    out.str(&f.name);
                    out.len(f.params.len());
                    for p in &f.params {
                        out.str(&p.name);
                        out.type_expr(&p.ty);
                    }
                    out.type_expr(&f.result);
                }
            }
        }
        Ok(())
    })
}

fn fixity(text: &str) -> Result<Fixity, Error> {
    Ok(match text {
        "prefix" => Fixity::Prefix,
        "left" => Fixity::InfixLeft,
        "right" => Fixity::InfixRight,
        "none" => Fixity::InfixNone,
        _ => return Err(config("an operator's fixity must be prefix, left, right, or none")),
    })
}

fn callable(index: i32) -> Option<u32> {
    u32::try_from(index).ok()
}

/// Applies the registrations to a builder: a list of a tag and its data, `T` and a type name, base type, and
/// callable; `O` and an operator token, fixity, binding power, result type, callable, and list of input types; or
/// `F` and a function name and callable. A callable is an `i32` index into the host's callables, or -1 for none.
/// Returns the builder and each custom operator's result type text.
fn register(
    mut b: EngineBuilder,
    declared: &[String],
    input: &mut Reader<'_>,
    engine: u32,
    shared: &Arc<host::Shared>,
) -> Result<(EngineBuilder, Vec<String>), Error> {
    let mut results = Vec::new();
    for _ in 0..input.u32()? {
        b = match input.u8()? {
            b'T' => {
                let name = input.str()?;
                let base = Prim::from_name(input.str()?)
                    .ok_or_else(|| config("a base type must be Int, Float, Str, or Bool"))?;
                let validator: Validator = match callable(input.i32()?) {
                    Some(i) => host::validator(engine, i),
                    None => Arc::new(|_: &Value| true),
                };
                b.custom_type(name, base, validator)?
            }
            b'O' => {
                let token = input.str()?.to_owned();
                let fixity = fixity(input.str()?)?;
                let binding_power = input.u32()?;
                let result_type = input.str()?.to_owned();
                let index = callable(input.i32()?);
                let input_types =
                    (0..input.u32()?).map(|_| input.str().map(str::to_owned)).collect::<Result<Vec<_>, _>>()?;
                results.push(result_type.clone());
                let def = OperatorDef { token, fixity, binding_power, input_types, result_type };
                match index {
                    Some(i) => b.operator_with(def, host::operator(engine, i, shared.clone(), results.len() - 1))?,
                    None => b.operator(def)?,
                }
            }
            b'F' => {
                let name = input.str()?.to_owned();
                match callable(input.i32()?) {
                    Some(i) if declared.contains(&name) => {
                        b.function(&name, host::function(engine, i, shared.clone(), name.clone()))
                    }
                    _ => b,
                }
            }
            _ => return Err(config("malformed registration")),
        };
    }
    Ok((b, results))
}

/// A named preset, or an explicit list written as a line break followed by each token and a line break, so the list
/// `["standard"]` and the list holding an empty token stay apart from the named preset and from the empty list.
fn preset(operators: &str) -> Result<Preset, Error> {
    match operators.strip_prefix('\n') {
        Some(list) => Preset::list(&list.split_terminator('\n').collect::<Vec<_>>()),
        None => Preset::named(operators),
    }
}

/// Builds an engine. The input is the schema text, the operator preset as `preset` reads it, and the registrations
/// `register` reads. `engine` is the number the host calls this engine's callables by. A `nesting_budget` other
/// than 0 refuses an engine whose maximum depth and precedence levels need more stack than that (see
/// `Engine::check_nesting_budget`), for a host whose runtime has less stack than the module assumes. Returns the
/// engine's handle as a `u32`.
#[unsafe(no_mangle)]
pub extern "C" fn amino_engine_new(
    len: u32,
    max_length: u32,
    max_depth: u32,
    strict: u32,
    engine: u32,
    nesting_budget: u32,
) -> u64 {
    run(len, |input, out| {
        let mut r = Reader { data: input };
        let schema = r.bytes()?;
        let operators = r.str()?;
        let builder = Engine::builder_from_bytes(schema)?
            .preset(preset(operators)?)
            .max_length(max_length as usize)
            .max_depth(max_depth as usize)
            .mode(if strict != 0 { Mode::Strict } else { Mode::Loose });
        let declared: Vec<String> = std::str::from_utf8(schema)
            .ok()
            .and_then(|s| parse_schema(s).ok())
            .map(|d| {
                d.into_iter()
                    .filter_map(|d| match d {
                        Decl::Func(f) => Some(f.name),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default();
        let shared = Arc::new(host::Shared::default());
        let (builder, results) = register(builder, &declared, &mut r, engine, &shared)?;
        let built = builder.build()?;
        if nesting_budget != 0 {
            built.check_nesting_budget(nesting_budget as usize)?;
        }
        let s = built.schema();
        let resolved = results.iter().map(|t| s.resolve_type_text(t).map(|e| e.ty)).collect::<Result<Vec<_>, _>>()?;
        let _ = shared.operators.set(resolved);
        let _ = shared.schema.set(s.clone());
        out.u32(OBJECTS.with(|o| o.borrow_mut().engines.insert(built)));
        Ok(())
    })
}

/// Releases an engine. Its compiled rules keep working until they are released.
#[unsafe(no_mangle)]
pub extern "C" fn amino_engine_free(handle: u32) {
    OBJECTS.with(|o| o.borrow_mut().engines.remove(handle));
}

/// Parses and type-checks expression text given as bytes. Returns the result type name.
#[unsafe(no_mangle)]
pub extern "C" fn amino_check(handle: u32, len: u32) -> u64 {
    run(len, |input, out| {
        out.str(&engine(handle)?.check_bytes(input)?.type_name);
        Ok(())
    })
}

/// Parses and type-checks expression text, and returns its result type name and its checked tree in post-order as
/// a list of nodes: `L`, a literal value, and its type; `F`, a field path, and its type; `C`, a function name, its
/// argument count as a `u32`, and its type; `P` or `I`, an operator token, the selected custom definition's index in
/// registration order as an `i64` (-1 for a built-in), and its type; or `N` and a byte that is 1 for `is not
/// missing`. Each node follows the nodes of its operands.
#[unsafe(no_mangle)]
pub extern "C" fn amino_tree(handle: u32, len: u32) -> u64 {
    run(len, |input, out| {
        let e = engine(handle)?;
        let text = match std::str::from_utf8(input) {
            Ok(t) => t,
            Err(_) => return e.check_bytes(input).map(|_| ()),
        };
        let (nodes, ty) = e.tree(text)?;
        out.str(&ty);
        out.len(nodes.len());
        for n in &nodes {
            out.tree_node(n);
        }
        Ok(())
    })
}

/// The engine's schema as schema text (SPEC.md §5.10).
#[unsafe(no_mangle)]
pub extern "C" fn amino_export(handle: u32) -> u64 {
    run(0, |_, out| {
        out.str(&engine(handle)?.schema().export());
        Ok(())
    })
}

/// Compiles expression text for evaluation. Returns the rule's handle as a `u32`, its result type name, and a byte
/// that is 1 when the result type is `Bool`.
#[unsafe(no_mangle)]
pub extern "C" fn amino_compile(handle: u32, len: u32) -> u64 {
    run(len, |input, out| {
        let e = engine(handle)?;
        let text = match std::str::from_utf8(input) {
            Ok(t) => t,
            Err(_) => return e.check_bytes(input).map(|_| ()),
        };
        let rule = e.compile(text)?;
        let (ty, condition) = (rule.type_name().to_owned(), rule.is_condition());
        out.u32(OBJECTS.with(|o| o.borrow_mut().rules.insert(Rc::new(rule))));
        out.str(&ty);
        out.u8(u8::from(condition));
        Ok(())
    })
}

/// Releases a compiled rule.
#[unsafe(no_mangle)]
pub extern "C" fn amino_rule_free(handle: u32) {
    OBJECTS.with(|o| o.borrow_mut().rules.remove(handle));
}

/// Validates records and evaluates rules of the engine against them, one record at a time and in order, stopping at
/// the first record validation rejects, so that no callback runs for a record after it. The input is `rules` rule
/// handles, each a `u32`, then a list of records, each a value. Returns the number of records reached as a `u32`,
/// then for each of them what validation reported: 0, a list of the paths loose mode made missing, and each rule's
/// outcome for the record; or 1, the message strict mode rejected it with, and a list of the paths that did not
/// conform, which ends the result. An outcome is a tag and its data: 0 false, 1 true, 2 an `Int` as an `i64`, 3 a
/// `Float` as its bits, 4 a `Str`, 5 unknown, or 6 an evaluation error and its message.
#[unsafe(no_mangle)]
pub extern "C" fn amino_eval(handle: u32, len: u32, rules: u32) -> u64 {
    run(len, |input, out| {
        let e = engine(handle)?;
        let mut r = Reader { data: input };
        let compiled = (0..rules)
            .map(|_| r.u32().and_then(|h| OBJECTS.with(|o| o.borrow().rules.get(h))))
            .collect::<Result<Vec<_>, _>>()?;
        let n = r.u32()? as usize;
        let mut records = Vec::with_capacity(n.min(r.data.len()));
        for _ in 0..n {
            records.push(r.json(0)?);
        }
        let count_at = out.0.len();
        out.u32(0);
        let mut reached = 0u32;
        for record in &records {
            reached += 1;
            let loaded = e.load(std::slice::from_ref(record));
            match &loaded.reports()[0] {
                Ok(warnings) => {
                    out.u8(0);
                    out.strs(warnings);
                    for rule in &compiled {
                        for o in rule.outcomes_loaded(&loaded)? {
                            out.outcome(&o);
                        }
                    }
                }
                Err(err) => {
                    out.u8(1);
                    out.str(&err.message);
                    out.strs(&loaded.rejected_paths()[0]);
                    break;
                }
            }
        }
        out.0[count_at..count_at + 4].copy_from_slice(&reached.to_le_bytes());
        Ok(())
    })
}

mod host {
    //! Calls into the host for custom type validators, function implementations, and custom operator
    //! implementations. The closures the core holds keep only the engine's number and an index.

    use super::*;

    #[cfg(target_family = "wasm")]
    #[link(wasm_import_module = "amino")]
    unsafe extern "C" {
        fn call(engine: u32, index: u32, args: *const u8, args_len: u32) -> u32;
        fn reply(address: *mut u8);
    }

    /// Outside WebAssembly there is no host to call, so every callable fails.
    #[cfg(not(target_family = "wasm"))]
    unsafe fn call(_engine: u32, _index: u32, _args: *const u8, _args_len: u32) -> u32 {
        FAILED
    }

    #[cfg(not(target_family = "wasm"))]
    unsafe fn reply(_address: *mut u8) {}

    const FAILED: u32 = 0x8000_0000;

    fn invoke(engine: u32, index: u32, args: &[u8]) -> Result<Vec<u8>, String> {
        let len = u32::try_from(args.len()).map_err(|_| "the arguments are too large")?;
        let status = unsafe { call(engine, index, args.as_ptr(), len) };
        let mut buf = vec![0u8; (status & !FAILED) as usize];
        unsafe { reply(buf.as_mut_ptr()) };
        if status & FAILED != 0 { Err(String::from_utf8_lossy(&buf).into_owned()) } else { Ok(buf) }
    }

    /// What the closures of one engine's registrations need once the engine is built.
    #[derive(Default)]
    pub struct Shared {
        pub schema: OnceLock<Schema>,
        /// Each custom operator's resolved result type, in registration order.
        pub operators: OnceLock<Vec<Ty>>,
    }

    fn args<'a>(schema: &Schema, values: impl ExactSizeIterator<Item = Option<&'a Value>>) -> Vec<u8> {
        let mut w = Writer::default();
        w.len(values.len());
        for v in values {
            w.value(schema, v);
        }
        w.0
    }

    /// Reads what the host returned as a value of the declared type, without constraints (SPEC.md §9.5 step 6).
    fn returned(reply: &[u8], schema: &Schema, ty: &Ty) -> Result<Option<Value>, String> {
        let json = Reader { data: reply }.json(0).map_err(|e| e.message)?;
        if matches!(json, Json::Null) {
            return Ok(None);
        }
        schema
            .conform_unconstrained(&json, ty)
            .map(Some)
            .ok_or_else(|| format!("returned a value that is not a {}", schema.type_name(ty)))
    }

    const NOT_BUILT: &str = "the engine is not built yet";

    pub fn validator(engine: u32, index: u32) -> Validator {
        Arc::new(move |v: &Value| {
            let mut w = Writer::default();
            w.len(1);
            match v {
                Value::Int(i) => {
                    w.u8(3);
                    w.i64(*i);
                }
                Value::Float(f) => {
                    w.u8(4);
                    w.f64(*f);
                }
                Value::Str(s) => {
                    w.u8(5);
                    w.str(s);
                }
                Value::Bool(b) => w.u8(if *b { 2 } else { 1 }),
                _ => return false,
            }
            invoke(engine, index, &w.0).is_ok_and(|r| r == [1])
        })
    }

    pub fn function(engine: u32, index: u32, shared: Arc<Shared>, name: String) -> FunctionImpl {
        Arc::new(move |values: &[Option<Value>]| {
            let schema = shared.schema.get().ok_or(NOT_BUILT)?;
            let (_, decl) = schema.function(&name).ok_or(NOT_BUILT)?;
            let reply = invoke(engine, index, &args(schema, values.iter().map(Option::as_ref)))?;
            returned(&reply, schema, &decl.result.ty)
        })
    }

    pub fn operator(engine: u32, index: u32, shared: Arc<Shared>, operator: usize) -> OperatorImpl {
        Arc::new(move |operands: &[Value]| {
            let schema = shared.schema.get().ok_or(NOT_BUILT)?;
            let result = shared.operators.get().and_then(|o| o.get(operator)).ok_or(NOT_BUILT)?;
            let reply = invoke(engine, index, &args(schema, operands.iter().map(Some)))?;
            returned(&reply, schema, result)?.ok_or_else(|| "returned null".to_owned())
        })
    }
}
