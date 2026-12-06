//! A recursive-descent parser for `spec/grammar/schema.peg`. Each function implements the rule it is named after.

use crate::error::{Code, Error, Result};
use crate::lex::{Cursor, Fail, PResult};
use crate::literal::Lit;

/// The deepest nesting of `List[...]` types and list literals a schema text may have. The spec sets no limit;
/// this one keeps recursion bounded (SPEC.md §12 recommends bounds for untrusted schemas).
pub const MAX_SCHEMA_NESTING: usize = 64;

/// A type as written in schema text.
#[derive(Clone, Debug, PartialEq)]
pub struct TypeExpr {
    pub kind: TypeKind,
    pub optional: bool,
    pub offset: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TypeKind {
    Name(String),
    List(Vec<TypeExpr>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ConstraintExpr {
    pub key: String,
    pub value: Lit,
    pub offset: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FieldDecl {
    pub name: String,
    pub ty: TypeExpr,
    pub constraints: Vec<ConstraintExpr>,
    pub offset: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StructDecl {
    pub name: String,
    pub fields: Vec<FieldDecl>,
    pub offset: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ParamDecl {
    pub name: String,
    pub ty: TypeExpr,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FuncDecl {
    pub name: String,
    pub params: Vec<ParamDecl>,
    pub result: TypeExpr,
    pub offset: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Decl {
    Field(FieldDecl),
    Struct(StructDecl),
    Func(FuncDecl),
}

/// Parses schema text against `schema.peg`. Reports `schema_parse` when the text does not match or a literal is out of range.
pub fn parse_schema(text: &str) -> Result<Vec<Decl>> {
    let mut p = SchemaParser { c: Cursor::new(text, MAX_SCHEMA_NESTING) };
    match p.schema() {
        Ok(Some(decls)) => {
            if let Some((at, msg)) = p.c.first_range_error() {
                return Err(Error::at(Code::SchemaParse, *at, msg.clone()));
            }
            Ok(decls)
        }
        Ok(None) => {
            let (at, msg) = p.c.unexpected();
            Err(Error::at(Code::SchemaParse, at, msg))
        }
        Err(Fail::Depth(at)) => {
            Err(Error::at(Code::SchemaParse, at, format!("types and lists nest deeper than {MAX_SCHEMA_NESTING}")))
        }
        Err(Fail::NoMatch) => unreachable!("NoMatch is reported as None"),
    }
}

/// Whether text matches `schema`, ignoring literal ranges and the nesting bound. For tests that compare the parser
/// with the PEG files; not part of the API.
#[cfg(feature = "testing")]
pub fn matches_grammar(text: &str) -> bool {
    let mut p = SchemaParser { c: Cursor::new(text, usize::MAX) };
    matches!(p.schema(), Ok(Some(_)))
}

/// Parses one type as schema text writes it, such as `ipv4` or `List[Int|Str]`, for custom operator signatures.
pub fn parse_type(text: &str) -> Result<TypeExpr> {
    let mut p = SchemaParser { c: Cursor::new(text, MAX_SCHEMA_NESTING) };
    match p.type_expr() {
        Ok(Some(t)) if p.c.at_end() => Ok(t),
        _ => Err(Error::new(Code::Config, format!("\"{text}\" is not a type"))),
    }
}

struct SchemaParser<'a> {
    c: Cursor<'a>,
}

impl<'a> SchemaParser<'a> {
    /// `schema <- line* final_line eof`, with `line <- s (declaration s)? comment? newline` and
    /// `final_line <- s (declaration s)? comment?`. A line and the final line share their content, so the
    /// content is parsed once and the newline or end of input decides which rule matched.
    fn schema(&mut self) -> PResult<Option<Vec<Decl>>> {
        let mut decls = Vec::new();
        loop {
            self.c.ws()?;
            let save = self.c.pos;
            match self.declaration()? {
                Some(d) => {
                    self.c.ws()?;
                    decls.push(d);
                }
                None => self.c.restore(save),
            }
            self.comment();
            if self.newline() {
                continue;
            }
            if self.c.at_end() {
                return Ok(Some(decls));
            }
            self.c.miss();
            return Ok(None);
        }
    }

    /// `declaration <- struct_def / func_def / field_def`.
    fn declaration(&mut self) -> PResult<Option<Decl>> {
        let save = self.c.pos;
        if let Some(s) = self.struct_def()? {
            return Ok(Some(Decl::Struct(s)));
        }
        self.c.restore(save);
        if let Some(f) = self.func_def()? {
            return Ok(Some(Decl::Func(f)));
        }
        self.c.restore(save);
        if let Some(f) = self.field_def()? {
            return Ok(Some(Decl::Field(f)));
        }
        self.c.restore(save);
        Ok(None)
    }

    /// `field_def <- identifier s ':' s type (s constraints)?`.
    fn field_def(&mut self) -> PResult<Option<FieldDecl>> {
        let offset = self.c.pos;
        let Some(name) = self.c.identifier()? else { return Ok(None) };
        self.c.ws()?;
        if !self.c.eat(b':')? {
            return Ok(None);
        }
        self.c.ws()?;
        let Some(ty) = self.type_expr()? else { return Ok(None) };
        let save = self.c.pos;
        self.c.ws()?;
        let constraints = match self.constraints()? {
            Some(cs) => cs,
            None => {
                self.c.restore(save);
                Vec::new()
            }
        };
        Ok(Some(FieldDecl { name: name.to_owned(), ty, constraints, offset }))
    }

    /// `type <- base_type optional?` with `base_type <- list_type / type_name`.
    fn type_expr(&mut self) -> PResult<Option<TypeExpr>> {
        let offset = self.c.pos;
        let kind = if self.c.sees_keyword("List") {
            let save = self.c.pos;
            match self.list_type()? {
                Some(k) => k,
                None => {
                    self.c.restore(save);
                    return Ok(None);
                }
            }
        } else {
            match self.c.identifier()? {
                Some(name) => TypeKind::Name(name.to_owned()),
                None => return Ok(None),
            }
        };
        let optional = self.c.eat(b'?')?;
        Ok(Some(TypeExpr { kind, optional, offset }))
    }

    /// `list_type <- LIST '[' s type (s '|' s type)* s ']'`.
    fn list_type(&mut self) -> PResult<Option<TypeKind>> {
        if !self.c.keyword("List")? {
            return Ok(None);
        }
        self.c.depth += 1;
        let r = self.list_type_body();
        self.c.depth -= 1;
        r
    }

    fn list_type_body(&mut self) -> PResult<Option<TypeKind>> {
        if !self.c.eat(b'[')? {
            return Ok(None);
        }
        self.c.ws()?;
        let Some(first) = self.type_expr()? else { return Ok(None) };
        let mut items = vec![first];
        loop {
            let save = self.c.pos;
            self.c.ws()?;
            if !self.c.eat(b'|')? {
                self.c.restore(save);
                break;
            }
            self.c.ws()?;
            match self.type_expr()? {
                Some(t) => items.push(t),
                None => {
                    self.c.restore(save);
                    break;
                }
            }
        }
        self.c.ws()?;
        if !self.c.eat(b']')? {
            return Ok(None);
        }
        Ok(Some(TypeKind::List(items)))
    }

    /// `struct_def <- STRUCT S identifier s '{' struct_body '}'`.
    fn struct_def(&mut self) -> PResult<Option<StructDecl>> {
        let offset = self.c.pos;
        if !self.c.keyword("struct")? {
            return Ok(None);
        }
        if !self.c.ws1()? {
            return Ok(None);
        }
        let Some(name) = self.c.identifier()? else { return Ok(None) };
        self.c.ws()?;
        if !self.c.eat(b'{')? {
            return Ok(None);
        }
        let Some(fields) = self.struct_body()? else { return Ok(None) };
        if !self.c.eat(b'}')? {
            return Ok(None);
        }
        Ok(Some(StructDecl { name: name.to_owned(), fields, offset }))
    }

    /// `struct_body <- gap (field_def (field_sep field_def)* (s ',')?)? gap`.
    fn struct_body(&mut self) -> PResult<Option<Vec<FieldDecl>>> {
        self.gap();
        let mut fields = Vec::new();
        let save = self.c.pos;
        match self.field_def()? {
            Some(first) => {
                fields.push(first);
                loop {
                    let save = self.c.pos;
                    if !self.field_sep()? {
                        self.c.restore(save);
                        break;
                    }
                    match self.field_def()? {
                        Some(f) => fields.push(f),
                        None => {
                            self.c.restore(save);
                            break;
                        }
                    }
                }
                let save = self.c.pos;
                self.c.ws()?;
                if !self.c.eat(b',')? {
                    self.c.restore(save);
                }
            }
            None => self.c.restore(save),
        }
        self.gap();
        Ok(Some(fields))
    }

    /// `field_sep <- s ',' gap / s comment? newline gap`.
    fn field_sep(&mut self) -> PResult<bool> {
        let save = self.c.pos;
        self.c.ws()?;
        if self.c.eat(b',')? {
            self.gap();
            return Ok(true);
        }
        self.c.restore(save);
        self.c.ws()?;
        self.comment();
        if self.newline() {
            self.gap();
            return Ok(true);
        }
        self.c.restore(save);
        Ok(false)
    }

    /// `gap <- ([ \t] / comment? newline)*`.
    fn gap(&mut self) {
        loop {
            match self.c.peek() {
                Some(b' ' | b'\t') => self.c.pos += 1,
                _ => {
                    let save = self.c.pos;
                    self.comment();
                    if !self.newline() {
                        self.c.restore(save);
                        return;
                    }
                }
            }
        }
    }

    /// `func_def <- identifier s ':' s '(' s params? s ')' s '->' s type`.
    fn func_def(&mut self) -> PResult<Option<FuncDecl>> {
        let offset = self.c.pos;
        let Some(name) = self.c.identifier()? else { return Ok(None) };
        self.c.ws()?;
        if !self.c.eat(b':')? {
            return Ok(None);
        }
        self.c.ws()?;
        if !self.c.eat(b'(')? {
            return Ok(None);
        }
        self.c.ws()?;
        let save = self.c.pos;
        let params = match self.params()? {
            Some(ps) => ps,
            None => {
                self.c.restore(save);
                Vec::new()
            }
        };
        self.c.ws()?;
        if !self.c.eat(b')')? {
            return Ok(None);
        }
        self.c.ws()?;
        if !self.c.eat_str("->")? {
            return Ok(None);
        }
        self.c.ws()?;
        let Some(result) = self.type_expr()? else { return Ok(None) };
        Ok(Some(FuncDecl { name: name.to_owned(), params, result, offset }))
    }

    /// `params <- param (s ',' s param)*`.
    fn params(&mut self) -> PResult<Option<Vec<ParamDecl>>> {
        let Some(first) = self.param()? else { return Ok(None) };
        let mut params = vec![first];
        loop {
            let save = self.c.pos;
            self.c.ws()?;
            if !self.c.eat(b',')? {
                self.c.restore(save);
                break;
            }
            self.c.ws()?;
            match self.param()? {
                Some(p) => params.push(p),
                None => {
                    self.c.restore(save);
                    break;
                }
            }
        }
        Ok(Some(params))
    }

    /// `param <- identifier s ':' s type`.
    fn param(&mut self) -> PResult<Option<ParamDecl>> {
        let save = self.c.pos;
        let Some(name) = self.c.identifier()? else { return Ok(None) };
        self.c.ws()?;
        if !self.c.eat(b':')? {
            self.c.restore(save);
            return Ok(None);
        }
        self.c.ws()?;
        match self.type_expr()? {
            Some(ty) => Ok(Some(ParamDecl { name: name.to_owned(), ty })),
            None => {
                self.c.restore(save);
                Ok(None)
            }
        }
    }

    /// `constraints <- '{' s constraint (s ',' s constraint)* s '}'`.
    fn constraints(&mut self) -> PResult<Option<Vec<ConstraintExpr>>> {
        if !self.c.eat(b'{')? {
            return Ok(None);
        }
        self.c.ws()?;
        let Some(first) = self.constraint()? else { return Ok(None) };
        let mut out = vec![first];
        loop {
            let save = self.c.pos;
            self.c.ws()?;
            if !self.c.eat(b',')? {
                self.c.restore(save);
                break;
            }
            self.c.ws()?;
            match self.constraint()? {
                Some(c) => out.push(c),
                None => {
                    self.c.restore(save);
                    break;
                }
            }
        }
        self.c.ws()?;
        if !self.c.eat(b'}')? {
            return Ok(None);
        }
        Ok(Some(out))
    }

    /// `constraint <- identifier s ':' s element`.
    fn constraint(&mut self) -> PResult<Option<ConstraintExpr>> {
        let save = self.c.pos;
        let Some(key) = self.c.identifier()? else { return Ok(None) };
        self.c.ws()?;
        if !self.c.eat(b':')? {
            self.c.restore(save);
            return Ok(None);
        }
        self.c.ws()?;
        match self.c.element()? {
            Some(value) => Ok(Some(ConstraintExpr { key: key.to_owned(), value, offset: save })),
            None => {
                self.c.restore(save);
                Ok(None)
            }
        }
    }

    /// `comment <- '#' (!newline .)*`, as an optional match.
    fn comment(&mut self) {
        if self.c.peek() == Some(b'#') {
            while !matches!(self.c.peek(), None | Some(b'\n' | b'\r')) {
                self.c.pos += 1;
            }
        }
    }

    /// `newline <- '\r\n' / '\n' / '\r'`.
    fn newline(&mut self) -> bool {
        match self.c.peek() {
            Some(b'\r') => {
                self.c.pos += if self.c.peek_at(1) == Some(b'\n') { 2 } else { 1 };
                true
            }
            Some(b'\n') => {
                self.c.pos += 1;
                true
            }
            _ => {
                self.c.miss();
                false
            }
        }
    }
}
