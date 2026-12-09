//! The schema language (SPEC.md §5): parsing, validation, and the resolved schema an engine checks expressions against.

pub mod parse;

use crate::error::{Code, Error, Result};
use crate::index::Map;
use crate::lex::is_reserved;
use crate::literal::Lit;
use crate::types::{CustomType, Elem, PatternMatcher, Prim, Ty};

use parse::{ConstraintExpr, FieldDecl, TypeExpr, TypeKind};
pub use parse::{Decl, parse_schema};

/// A validated constraint (SPEC.md §5.6).
#[derive(Clone, Debug)]
pub enum Constraint {
    Min(Lit),
    Max(Lit),
    ExclusiveMin(Lit),
    ExclusiveMax(Lit),
    MinLength(u64),
    MaxLength(u64),
    ExactLength(u64),
    Pattern(Pattern),
    OneOf(Vec<Lit>),
    Const(Lit),
    MinItems(u64),
    MaxItems(u64),
    Unique(bool),
}

impl Constraint {
    /// The constraint's key, as schema text writes it.
    pub fn key(&self) -> &'static str {
        match self {
            Constraint::Min(_) => "min",
            Constraint::Max(_) => "max",
            Constraint::ExclusiveMin(_) => "exclusiveMin",
            Constraint::ExclusiveMax(_) => "exclusiveMax",
            Constraint::MinLength(_) => "minLength",
            Constraint::MaxLength(_) => "maxLength",
            Constraint::ExactLength(_) => "exactLength",
            Constraint::Pattern(_) => "pattern",
            Constraint::OneOf(_) => "oneOf",
            Constraint::Const(_) => "const",
            Constraint::MinItems(_) => "minItems",
            Constraint::MaxItems(_) => "maxItems",
            Constraint::Unique(_) => "unique",
        }
    }

    /// The constraint's value as a literal.
    pub fn value(&self) -> Lit {
        match self {
            Constraint::Min(l) | Constraint::Max(l) | Constraint::ExclusiveMin(l) | Constraint::ExclusiveMax(l) => {
                l.clone()
            }
            Constraint::Const(l) => l.clone(),
            Constraint::MinLength(n)
            | Constraint::MaxLength(n)
            | Constraint::ExactLength(n)
            | Constraint::MinItems(n)
            | Constraint::MaxItems(n) => Lit::Int(*n as i64),
            Constraint::Pattern(p) => Lit::Str(p.source.clone()),
            Constraint::OneOf(items) => Lit::List(items.clone()),
            Constraint::Unique(b) => Lit::Bool(*b),
        }
    }

    /// The constraint as schema text writes it: `key: value`.
    pub fn text(&self) -> String {
        format!("{}: {}", self.key(), self.value())
    }
}

/// A `pattern` constraint: the I-Regexp as written, and how to match it when the `eval` feature is on.
#[derive(Clone, Debug)]
pub struct Pattern {
    pub source: String,
    #[cfg(feature = "regex")]
    regex: regex::Regex,
    #[cfg(all(feature = "eval", not(feature = "regex")))]
    ecma: String,
    #[cfg(all(feature = "eval", not(feature = "regex")))]
    matcher: PatternMatcher,
}

impl Pattern {
    /// Whether the whole value matches the pattern (SPEC.md §8.3).
    #[cfg(feature = "eval")]
    pub fn is_match(&self, value: &str) -> bool {
        #[cfg(feature = "regex")]
        {
            self.regex.is_match(value)
        }
        #[cfg(not(feature = "regex"))]
        {
            (self.matcher.0)(&self.ecma, value)
        }
    }

    /// The pattern translated for an ECMAScript `RegExp` with the `u` flag, in builds that match with one.
    #[cfg(all(feature = "eval", not(feature = "regex")))]
    pub fn ecma_source(&self) -> &str {
        &self.ecma
    }
}

#[derive(Clone, Debug)]
pub struct Field {
    pub name: String,
    pub ty: Elem,
    pub constraints: Vec<Constraint>,
}

#[derive(Clone, Debug)]
pub struct Struct {
    pub name: String,
    pub fields: Vec<Field>,
    index: Map<String, usize>,
}

impl Struct {
    pub fn field(&self, name: &str) -> Option<(usize, &Field)> {
        self.index.get(name).map(|&i| (i, &self.fields[i]))
    }
}

#[derive(Clone, Debug)]
pub struct Param {
    pub name: String,
    pub ty: Elem,
}

#[derive(Clone, Debug)]
pub struct Function {
    pub name: String,
    pub params: Vec<Param>,
    pub result: Elem,
}

impl Function {
    /// The number of parameters before the first optional one.
    pub fn required(&self) -> usize {
        self.params.iter().take_while(|p| !p.ty.optional).count()
    }
}

/// A schema after validation (SPEC.md §5.8), with every type name resolved.
#[derive(Clone, Debug)]
pub struct Schema {
    pub fields: Vec<Field>,
    pub structs: Vec<Struct>,
    pub functions: Vec<Function>,
    pub custom_types: Vec<CustomType>,
    field_index: Map<String, usize>,
    function_index: Map<String, usize>,
    matcher: Option<PatternMatcher>,
}

/// Type names reserved for a future version (SPEC.md §5.3).
pub const RESERVED_TYPE_NAMES: [&str; 4] = ["Date", "Time", "DateTime", "Duration"];

fn invalid(offset: usize, msg: impl Into<String>) -> Error {
    Error::at(Code::SchemaValidation, offset, msg)
}

impl Schema {
    /// Parses and validates schema text against the given custom types.
    pub fn new(text: &str, custom_types: Vec<CustomType>) -> Result<Schema> {
        Self::with_matcher(text, custom_types, None)
    }

    /// Like [`Schema::new`], with the matcher `pattern` constraints use in builds without the `regex` feature.
    pub fn with_matcher(text: &str, custom_types: Vec<CustomType>, matcher: Option<PatternMatcher>) -> Result<Schema> {
        let decls = parse_schema(text)?;
        Self::from_decls(decls, custom_types, matcher)
    }

    pub fn field(&self, name: &str) -> Option<(usize, &Field)> {
        self.field_index.get(name).map(|&i| (i, &self.fields[i]))
    }

    /// Resolves type text, as written in schema text, against this schema's structs and custom types. Used for
    /// custom operator signatures (SPEC.md §6.5).
    pub fn resolve_type_text(&self, text: &str) -> Result<Elem> {
        let t = parse::parse_type(text)?;
        let structs: Map<String, usize> = self.structs.iter().enumerate().map(|(i, s)| (s.name.clone(), i)).collect();
        Resolver { structs: &structs, customs: &self.custom_types }.elem(&t)
    }

    pub fn function(&self, name: &str) -> Option<(usize, &Function)> {
        self.function_index.get(name).map(|&i| (i, &self.functions[i]))
    }

    /// The primitive base type of a type, if it has one.
    pub fn prim(&self, ty: &Ty) -> Option<Prim> {
        match ty {
            Ty::Prim(p) => Some(*p),
            Ty::Custom(i) => Some(self.custom_types[*i].base),
            _ => None,
        }
    }

    /// Every `pattern` constraint of the schema, on top-level and struct fields.
    pub fn patterns(&self) -> Vec<&Pattern> {
        self.fields
            .iter()
            .chain(self.structs.iter().flat_map(|s| s.fields.iter()))
            .flat_map(|f| f.constraints.iter())
            .filter_map(|c| match c {
                Constraint::Pattern(p) => Some(p),
                _ => None,
            })
            .collect()
    }

    /// The name of a type as SPEC.md §7.6 reports it. A list type names each of its element types, so the list
    /// literal `['a', 'b']` is `List[Str|Str]` (§7.1).
    pub fn type_name(&self, ty: &Ty) -> String {
        match ty {
            Ty::Prim(p) => p.name().to_owned(),
            Ty::Custom(i) => self.custom_types[*i].name.clone(),
            Ty::Struct(i) => self.structs[*i].name.clone(),
            Ty::List(elems) => {
                let inner: Vec<String> = elems.iter().map(|e| self.elem_text(e)).collect();
                format!("List[{}]", inner.join("|"))
            }
        }
    }

    /// A declared type as schema text writes it: its type name, with `?` when it is optional.
    pub fn elem_text(&self, e: &Elem) -> String {
        format!("{}{}", self.type_name(&e.ty), if e.optional { "?" } else { "" })
    }

    /// Schema text that denotes this schema (SPEC.md §5.10): structs, then fields, then functions, one declaration
    /// per line, with each field's constraints as written.
    pub fn export(&self) -> String {
        let field = |f: &Field| {
            let mut out = format!("{}: {}", f.name, self.elem_text(&f.ty));
            if !f.constraints.is_empty() {
                let items: Vec<String> = f.constraints.iter().map(Constraint::text).collect();
                out.push_str(&format!(" {{{}}}", items.join(", ")));
            }
            out
        };
        let mut lines = Vec::new();
        for st in &self.structs {
            let fields: Vec<String> = st.fields.iter().map(field).collect();
            lines.push(format!("struct {} {{ {} }}", st.name, fields.join(", ")));
        }
        lines.extend(self.fields.iter().map(field));
        for f in &self.functions {
            let params: Vec<String> =
                f.params.iter().map(|p| format!("{}: {}", p.name, self.elem_text(&p.ty))).collect();
            lines.push(format!("{}: ({}) -> {}", f.name, params.join(", "), self.elem_text(&f.result)));
        }
        lines.join("\n")
    }

    fn from_decls(decls: Vec<Decl>, custom_types: Vec<CustomType>, matcher: Option<PatternMatcher>) -> Result<Schema> {
        let mut names: Map<&str, usize> = Map::default();
        let mut struct_names: Map<String, usize> = Map::default();
        let mut struct_count = 0;
        for d in &decls {
            let (name, offset) = match d {
                Decl::Field(f) => (f.name.as_str(), f.offset),
                Decl::Struct(s) => (s.name.as_str(), s.offset),
                Decl::Func(f) => (f.name.as_str(), f.offset),
            };
            if names.insert(name, offset).is_some() {
                return Err(invalid(offset, format!("{name} is declared more than once")));
            }
            if let Decl::Struct(s) = d {
                if Prim::from_name(&s.name).is_some()
                    || RESERVED_TYPE_NAMES.contains(&s.name.as_str())
                    || custom_types.iter().any(|c| c.name == s.name)
                {
                    return Err(invalid(
                        s.offset,
                        format!("struct {} is named like a type that already exists", s.name),
                    ));
                }
                struct_names.insert(s.name.clone(), struct_count);
                struct_count += 1;
            }
        }

        let resolver = Resolver { structs: &struct_names, customs: &custom_types };
        let mut fields = Vec::new();
        let mut structs = Vec::new();
        let mut functions = Vec::new();
        for d in &decls {
            match d {
                Decl::Field(f) => fields.push(resolver.field(f)?),
                Decl::Struct(s) => {
                    let mut index = Map::default();
                    let mut sf = Vec::new();
                    for f in &s.fields {
                        if index.insert(f.name.clone(), sf.len()).is_some() {
                            return Err(invalid(
                                f.offset,
                                format!("struct {} has two fields named {}", s.name, f.name),
                            ));
                        }
                        sf.push(resolver.field(f)?);
                    }
                    structs.push(Struct { name: s.name.clone(), fields: sf, index });
                }
                Decl::Func(f) => {
                    let mut seen = Map::default();
                    let mut params = Vec::new();
                    let mut optional_seen = false;
                    for p in &f.params {
                        if seen.insert(p.name.as_str(), ()).is_some() {
                            return Err(invalid(
                                f.offset,
                                format!("function {} has two parameters named {}", f.name, p.name),
                            ));
                        }
                        let ty = resolver.elem(&p.ty)?;
                        if ty.optional {
                            optional_seen = true;
                        } else if optional_seen {
                            return Err(invalid(
                                f.offset,
                                format!("function {}: required parameter {} follows an optional one", f.name, p.name),
                            ));
                        }
                        params.push(Param { name: p.name.clone(), ty });
                    }
                    functions.push(Function { name: f.name.clone(), params, result: resolver.elem(&f.result)? });
                }
            }
        }

        let schema_structs = structs;
        check_cycles(&schema_structs)?;

        let field_index = fields.iter().enumerate().map(|(i, f)| (f.name.clone(), i)).collect();
        let function_index = functions.iter().enumerate().map(|(i, f)| (f.name.clone(), i)).collect();
        let mut schema =
            Schema { fields, structs: schema_structs, functions, custom_types, field_index, function_index, matcher };
        schema.attach_constraints(&decls)?;
        Ok(schema)
    }

    fn attach_constraints(&mut self, decls: &[Decl]) -> Result<()> {
        let mut top = 0;
        let mut st = 0;
        for d in decls {
            match d {
                Decl::Field(f) => {
                    let ty = self.fields[top].ty.clone();
                    let cs = self.constraints_for(f, &ty)?;
                    self.fields[top].constraints = cs;
                    top += 1;
                }
                Decl::Struct(s) => {
                    for (i, f) in s.fields.iter().enumerate() {
                        let ty = self.structs[st].fields[i].ty.clone();
                        let cs = self.constraints_for(f, &ty)?;
                        self.structs[st].fields[i].constraints = cs;
                    }
                    st += 1;
                }
                Decl::Func(_) => {}
            }
        }
        Ok(())
    }

    /// Validates a field's constraint block against SPEC.md §5.6.
    fn constraints_for(&self, f: &FieldDecl, ty: &Elem) -> Result<Vec<Constraint>> {
        if f.constraints.is_empty() {
            return Ok(Vec::new());
        }
        let mut seen: Map<&str, ()> = Map::default();
        for c in &f.constraints {
            if seen.insert(c.key.as_str(), ()).is_some() {
                return Err(invalid(c.offset, format!("constraint {} appears twice on {}", c.key, f.name)));
            }
        }
        enum Base {
            P(Prim),
            List,
        }
        let base = match &ty.ty {
            Ty::Struct(_) => {
                return Err(invalid(f.offset, format!("{} has a struct type and cannot have constraints", f.name)));
            }
            Ty::List(_) => Base::List,
            other => Base::P(self.prim(other).expect("primitive or custom type")),
        };
        let mut out = Vec::new();
        for c in &f.constraints {
            let ConstraintExpr { key, value, offset } = c;
            let wrong = |what: &str| invalid(*offset, format!("{key} on {} needs {what}", f.name));
            let not_applicable = || invalid(*offset, format!("{key} does not apply to the type of {}", f.name));
            let applies = |ok: bool| if ok { Ok(()) } else { Err(not_applicable()) };
            let non_negative = |v: &Lit| match v {
                Lit::Int(n) if *n >= 0 => Ok(*n as u64),
                _ => Err(wrong("a non-negative Int")),
            };
            let of_base = |v: &Lit, p: Prim| {
                matches!(
                    (v, p),
                    (Lit::Int(_), Prim::Int)
                        | (Lit::Int(_) | Lit::Float(_), Prim::Float)
                        | (Lit::Str(_), Prim::Str)
                        | (Lit::Bool(_), Prim::Bool)
                )
            };
            let numeric = matches!(base, Base::P(p) if p.is_numeric());
            let string = matches!(base, Base::P(Prim::Str));
            let list = matches!(base, Base::List);
            let constraint = match key.as_str() {
                "min" | "max" | "exclusiveMin" | "exclusiveMax" => {
                    applies(numeric)?;
                    if !value.is_number() {
                        return Err(wrong("a number"));
                    }
                    let v = value.clone();
                    match key.as_str() {
                        "min" => Constraint::Min(v),
                        "max" => Constraint::Max(v),
                        "exclusiveMin" => Constraint::ExclusiveMin(v),
                        _ => Constraint::ExclusiveMax(v),
                    }
                }
                "minLength" | "maxLength" | "exactLength" => {
                    applies(string)?;
                    let n = non_negative(value)?;
                    match key.as_str() {
                        "minLength" => Constraint::MinLength(n),
                        "maxLength" => Constraint::MaxLength(n),
                        _ => Constraint::ExactLength(n),
                    }
                }
                "pattern" => {
                    applies(string)?;
                    let Lit::Str(src) = value else { return Err(wrong("a Str")) };
                    Constraint::Pattern(compile_pattern(src, *offset, self.matcher.as_ref())?)
                }
                "oneOf" => {
                    let Base::P(p) = base else { return Err(not_applicable()) };
                    let Lit::List(items) = value else { return Err(wrong("a list")) };
                    if !items.iter().all(|v| of_base(v, p)) {
                        return Err(wrong(&format!("a list of {} literals", p.name())));
                    }
                    Constraint::OneOf(items.clone())
                }
                "const" => {
                    let Base::P(p) = base else { return Err(not_applicable()) };
                    if !of_base(value, p) {
                        return Err(wrong(&format!("a {} literal", p.name())));
                    }
                    Constraint::Const(value.clone())
                }
                "minItems" | "maxItems" => {
                    applies(list)?;
                    let n = non_negative(value)?;
                    if key == "minItems" { Constraint::MinItems(n) } else { Constraint::MaxItems(n) }
                }
                "unique" => {
                    applies(list)?;
                    let Lit::Bool(b) = value else { return Err(wrong("a Bool")) };
                    Constraint::Unique(*b)
                }
                _ => return Err(invalid(*offset, format!("unknown constraint {key}"))),
            };
            out.push(constraint);
        }
        Ok(out)
    }
}

fn compile_pattern(src: &str, offset: usize, matcher: Option<&PatternMatcher>) -> Result<Pattern> {
    use crate::iregexp::{Dialect, translate};
    let not_i_regexp = |e: String| invalid(offset, format!("pattern '{src}' is not an I-Regexp: {e}"));
    #[cfg(feature = "regex")]
    {
        let _ = matcher;
        let translated = translate(src, Dialect::Regex).map_err(not_i_regexp)?;
        let regex = regex::Regex::new(&translated)
            .map_err(|e| invalid(offset, format!("pattern '{src}' cannot be compiled: {e}")))?;
        Ok(Pattern { source: src.to_owned(), regex })
    }
    #[cfg(all(feature = "eval", not(feature = "regex")))]
    {
        let ecma = translate(src, Dialect::EcmaScript).map_err(not_i_regexp)?;
        let Some(matcher) = matcher.cloned() else {
            return Err(Error::new(Code::Config, "this build has no regex engine; register a pattern matcher"));
        };
        Ok(Pattern { source: src.to_owned(), ecma, matcher })
    }
    #[cfg(not(feature = "eval"))]
    {
        let _ = matcher;
        translate(src, Dialect::Regex).map_err(not_i_regexp)?;
        Ok(Pattern { source: src.to_owned() })
    }
}

struct Resolver<'a> {
    structs: &'a Map<String, usize>,
    customs: &'a [CustomType],
}

impl Resolver<'_> {
    fn field(&self, f: &FieldDecl) -> Result<Field> {
        Ok(Field { name: f.name.clone(), ty: self.elem(&f.ty)?, constraints: Vec::new() })
    }

    fn elem(&self, t: &TypeExpr) -> Result<Elem> {
        let ty = match &t.kind {
            TypeKind::Name(n) => {
                if let Some(p) = Prim::from_name(n) {
                    Ty::Prim(p)
                } else if let Some(&i) = self.structs.get(n) {
                    Ty::Struct(i)
                } else if let Some(i) = self.customs.iter().position(|c| &c.name == n) {
                    Ty::Custom(i)
                } else {
                    return Err(invalid(t.offset, format!("unknown type {n}")));
                }
            }
            TypeKind::List(items) => Ty::List(items.iter().map(|i| self.elem(i)).collect::<Result<_>>()?),
        };
        Ok(Elem { ty, optional: t.optional })
    }
}

fn struct_refs(ty: &Ty, out: &mut Vec<usize>) {
    match ty {
        Ty::Struct(i) => out.push(*i),
        Ty::List(elems) => elems.iter().for_each(|e| struct_refs(&e.ty, out)),
        _ => {}
    }
}

/// SPEC.md §5.8 rule 5: no struct contains itself through struct fields, list element types, or optional types.
fn check_cycles(structs: &[Struct]) -> Result<()> {
    let edges: Vec<Vec<usize>> = structs
        .iter()
        .map(|s| {
            let mut out = Vec::new();
            s.fields.iter().for_each(|f| struct_refs(&f.ty.ty, &mut out));
            out
        })
        .collect();
    let mut state = vec![0u8; structs.len()];
    fn visit(i: usize, edges: &[Vec<usize>], state: &mut [u8], structs: &[Struct]) -> Result<()> {
        state[i] = 1;
        for &j in &edges[i] {
            match state[j] {
                1 => {
                    return Err(Error::new(
                        Code::SchemaValidation,
                        format!("struct {} contains itself", structs[j].name),
                    ));
                }
                0 => visit(j, edges, state, structs)?,
                _ => {}
            }
        }
        state[i] = 2;
        Ok(())
    }
    for i in 0..structs.len() {
        if state[i] == 0 {
            visit(i, &edges, &mut state, structs)?;
        }
    }
    Ok(())
}

/// Checks a custom type registration against SPEC.md §5.7.
pub fn check_custom_type_name(name: &str, existing: &[CustomType]) -> Result<()> {
    if !crate::lex::is_name(name)
        || is_reserved(name)
        || Prim::from_name(name).is_some()
        || RESERVED_TYPE_NAMES.contains(&name)
    {
        return Err(Error::new(Code::Config, format!("\"{name}\" cannot be the name of a custom type")));
    }
    if existing.iter().any(|c| c.name == name) {
        return Err(Error::new(Code::Config, format!("custom type {name} is already registered")));
    }
    Ok(())
}
