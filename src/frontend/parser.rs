use std::collections::HashMap;

use crate::diag::{DiagBag, Span};
use crate::frontend::ast::*;
use crate::frontend::token::{Token, TokenKind};

pub fn parse(tokens: &[Token], diags: &mut DiagBag) -> TranslationUnit {
    let mut p = Parser {
        tokens,
        pos: 0,
        diags,
        typedef_scopes: vec![HashMap::new()],
    };
    p.parse_translation_unit()
}

struct Parser<'a> {
    tokens: &'a [Token],
    pos: usize,
    diags: &'a mut DiagBag,
    /// Scoped symbol table: `true` => typedef name, `false` => non-typedef identifier shadowing outer typedef.
    typedef_scopes: Vec<HashMap<String, bool>>,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> &'a Token {
        self.tokens
            .get(self.pos)
            .unwrap_or_else(|| self.tokens.last().unwrap())
    }

    fn peek_at(&self, offset: usize) -> &'a Token {
        self.tokens
            .get(self.pos + offset)
            .unwrap_or_else(|| self.tokens.last().unwrap())
    }

    fn bump(&mut self) -> &'a Token {
        let tok = self.peek();
        if self.pos + 1 < self.tokens.len() {
            self.pos += 1;
        }
        tok
    }

    fn at(&self, kind: &TokenKind) -> bool {
        &self.peek().kind == kind
    }

    fn eat(&mut self, kind: &TokenKind) -> bool {
        if self.at(kind) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, kind: &TokenKind, msg: &str) -> Span {
        if self.at(kind) {
            self.bump().span
        } else {
            let sp = self.peek().span;
            self.diags.error(sp, msg);
            sp
        }
    }

    fn push_scope(&mut self) {
        self.typedef_scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        if self.typedef_scopes.len() > 1 {
            self.typedef_scopes.pop();
        }
    }

    fn define_typedef(&mut self, name: &str) {
        if let Some(scope) = self.typedef_scopes.last_mut() {
            scope.insert(name.to_string(), true);
        }
    }

    fn define_ordinary(&mut self, name: &str) {
        if let Some(scope) = self.typedef_scopes.last_mut() {
            scope.insert(name.to_string(), false);
        }
    }

    fn is_typedef_name(&self, name: &str) -> bool {
        for scope in self.typedef_scopes.iter().rev() {
            if let Some(&is_td) = scope.get(name) {
                return is_td;
            }
        }
        false
    }

    fn is_type_start(&self) -> bool {
        self.is_type_start_at(0)
    }

    fn is_type_start_at(&self, offset: usize) -> bool {
        match &self.peek_at(offset).kind {
            TokenKind::Typedef
            | TokenKind::Extern
            | TokenKind::Static
            | TokenKind::Auto
            | TokenKind::Register
            | TokenKind::Inline
            | TokenKind::Const
            | TokenKind::Volatile
            | TokenKind::Restrict
            | TokenKind::Void
            | TokenKind::Bool
            | TokenKind::Char
            | TokenKind::Short
            | TokenKind::Int
            | TokenKind::Long
            | TokenKind::Float
            | TokenKind::Double
            | TokenKind::Signed
            | TokenKind::Unsigned
            | TokenKind::Struct
            | TokenKind::Union
            | TokenKind::Enum => true,
            TokenKind::Ident(name) => self.is_typedef_name(name),
            _ => false,
        }
    }

    fn is_type_name_start(&self, offset: usize) -> bool {
        match &self.peek_at(offset).kind {
            TokenKind::Const
            | TokenKind::Volatile
            | TokenKind::Restrict
            | TokenKind::Void
            | TokenKind::Bool
            | TokenKind::Char
            | TokenKind::Short
            | TokenKind::Int
            | TokenKind::Long
            | TokenKind::Float
            | TokenKind::Double
            | TokenKind::Signed
            | TokenKind::Unsigned
            | TokenKind::Struct
            | TokenKind::Union
            | TokenKind::Enum => true,
            TokenKind::Ident(name) => self.is_typedef_name(name),
            _ => false,
        }
    }

    fn parse_translation_unit(&mut self) -> TranslationUnit {
        let mut items = Vec::new();
        while !self.at(&TokenKind::Eof) {
            if self.eat(&TokenKind::Semi) {
                continue;
            }
            let start_pos = self.pos;
            if let Some(item) = self.parse_top_level() {
                items.push(item);
            } else if self.pos == start_pos {
                // Recovery: avoid infinite loop
                let sp = self.bump().span;
                self.diags.error(sp, "unexpected token at top level");
            }
        }
        TranslationUnit { items }
    }

    fn parse_top_level(&mut self) -> Option<TopLevel> {
        let start_span = self.peek().span;
        let specs = self.parse_decl_specs(true)?;

        // Tag-only declaration like `struct Foo { int x; };`
        if self.eat(&TokenKind::Semi) {
            return Some(TopLevel::Decl(DeclGroup {
                span: start_span.merge(self.peek().span),
                specs,
                declarators: Vec::new(),
            }));
        }

        let first_decl = self.parse_declarator(false);
        let is_typedef = specs.storage == Some(StorageClass::Typedef);

        // Function definition: declarator immediately followed by `{`
        if !is_typedef && self.at(&TokenKind::LBrace) {
            if let Some(name) = &first_decl.name {
                self.define_ordinary(name);
            }
            self.push_scope();
            // Register parameter names as ordinary identifiers so they can shadow outer typedefs
            if let Some(DerivedDecl::Func { params, .. }) = first_decl.derived.first() {
                for param in params {
                    if let Some(ref d) = param.decl {
                        if let Some(ref pname) = d.name {
                            self.define_ordinary(pname);
                        }
                    }
                }
            }
            let body = self.parse_compound_stmt_inner();
            self.pop_scope();
            let span = start_span.merge(body.span);
            return Some(TopLevel::FuncDef(FuncDef {
                specs,
                decl: first_decl,
                body,
                span,
            }));
        }

        // Otherwise regular declaration group
        let mut declarators = Vec::new();
        let mut cur_decl = first_decl;
        loop {
            if let Some(name) = &cur_decl.name {
                if is_typedef {
                    self.define_typedef(name);
                } else {
                    self.define_ordinary(name);
                }
            }
            let init = if self.eat(&TokenKind::Eq) {
                Some(self.parse_initializer())
            } else {
                None
            };
            let span = cur_decl.span;
            declarators.push(InitDeclarator {
                decl: cur_decl,
                init,
                span,
            });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
            cur_decl = self.parse_declarator(false);
        }
        let end = self.expect(&TokenKind::Semi, "expected ';' after declaration");
        Some(TopLevel::Decl(DeclGroup {
            specs,
            declarators,
            span: start_span.merge(end),
        }))
    }

    fn parse_decl_group(&mut self) -> DeclGroup {
        let start_span = self.peek().span;
        let specs = self.parse_decl_specs(true).unwrap_or_default();
        if self.eat(&TokenKind::Semi) {
            return DeclGroup {
                span: start_span,
                specs,
                declarators: Vec::new(),
            };
        }
        let is_typedef = specs.storage == Some(StorageClass::Typedef);
        let mut declarators = Vec::new();
        loop {
            let decl = self.parse_declarator(false);
            if let Some(name) = &decl.name {
                if is_typedef {
                    self.define_typedef(name);
                } else {
                    self.define_ordinary(name);
                }
            }
            let init = if self.eat(&TokenKind::Eq) {
                Some(self.parse_initializer())
            } else {
                None
            };
            let span = decl.span;
            declarators.push(InitDeclarator { decl, init, span });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        let end = self.expect(&TokenKind::Semi, "expected ';' after declaration");
        DeclGroup {
            specs,
            declarators,
            span: start_span.merge(end),
        }
    }

    fn parse_decl_specs(&mut self, allow_storage: bool) -> Option<DeclSpecs> {
        let start = self.peek().span;
        let mut ds = DeclSpecs {
            span: start,
            ..DeclSpecs::default()
        };
        let mut has_type_spec = false;
        let mut saw_any = false;

        loop {
            match &self.peek().kind {
                TokenKind::Typedef if allow_storage => {
                    self.set_storage(&mut ds, StorageClass::Typedef);
                    self.bump();
                    saw_any = true;
                }
                TokenKind::Extern if allow_storage => {
                    self.set_storage(&mut ds, StorageClass::Extern);
                    self.bump();
                    saw_any = true;
                }
                TokenKind::Static if allow_storage => {
                    self.set_storage(&mut ds, StorageClass::Static);
                    self.bump();
                    saw_any = true;
                }
                TokenKind::Auto if allow_storage => {
                    self.set_storage(&mut ds, StorageClass::Auto);
                    self.bump();
                    saw_any = true;
                }
                TokenKind::Register if allow_storage => {
                    self.set_storage(&mut ds, StorageClass::Register);
                    self.bump();
                    saw_any = true;
                }
                TokenKind::Inline if allow_storage => {
                    ds.is_inline = true;
                    self.bump();
                    saw_any = true;
                }
                TokenKind::Const => {
                    ds.quals.is_const = true;
                    self.bump();
                    saw_any = true;
                }
                TokenKind::Volatile => {
                    ds.quals.is_volatile = true;
                    self.bump();
                    saw_any = true;
                }
                TokenKind::Restrict => {
                    ds.quals.is_restrict = true;
                    self.bump();
                    saw_any = true;
                }
                TokenKind::Void => {
                    ds.specs.push(TypeSpec::Void);
                    has_type_spec = true;
                    saw_any = true;
                    self.bump();
                }
                TokenKind::Bool => {
                    ds.specs.push(TypeSpec::Bool);
                    has_type_spec = true;
                    saw_any = true;
                    self.bump();
                }
                TokenKind::Char => {
                    ds.specs.push(TypeSpec::Char);
                    has_type_spec = true;
                    saw_any = true;
                    self.bump();
                }
                TokenKind::Short => {
                    ds.specs.push(TypeSpec::Short);
                    has_type_spec = true;
                    saw_any = true;
                    self.bump();
                }
                TokenKind::Int => {
                    ds.specs.push(TypeSpec::Int);
                    has_type_spec = true;
                    saw_any = true;
                    self.bump();
                }
                TokenKind::Long => {
                    ds.specs.push(TypeSpec::Long);
                    has_type_spec = true;
                    saw_any = true;
                    self.bump();
                }
                TokenKind::Float => {
                    ds.specs.push(TypeSpec::Float);
                    has_type_spec = true;
                    saw_any = true;
                    self.bump();
                }
                TokenKind::Double => {
                    ds.specs.push(TypeSpec::Double);
                    has_type_spec = true;
                    saw_any = true;
                    self.bump();
                }
                TokenKind::Signed => {
                    ds.specs.push(TypeSpec::Signed);
                    has_type_spec = true;
                    saw_any = true;
                    self.bump();
                }
                TokenKind::Unsigned => {
                    ds.specs.push(TypeSpec::Unsigned);
                    has_type_spec = true;
                    saw_any = true;
                    self.bump();
                }
                TokenKind::Struct | TokenKind::Union => {
                    let s = self.parse_struct_or_union();
                    ds.specs.push(TypeSpec::StructOrUnion(s));
                    has_type_spec = true;
                    saw_any = true;
                }
                TokenKind::Enum => {
                    let e = self.parse_enum();
                    ds.specs.push(TypeSpec::Enum(e));
                    has_type_spec = true;
                    saw_any = true;
                }
                TokenKind::Ident(name) if !has_type_spec && self.is_typedef_name(name) => {
                    let n = name.clone();
                    self.bump();
                    ds.specs.push(TypeSpec::TypedefName(n));
                    has_type_spec = true;
                    saw_any = true;
                }
                _ => break,
            }
        }

        if !saw_any {
            return None;
        }
        ds.span = start.merge(self.peek().span);
        Some(ds)
    }

    fn set_storage(&mut self, ds: &mut DeclSpecs, sc: StorageClass) {
        if ds.storage.is_some() {
            self.diags
                .error(self.peek().span, "multiple storage classes in declaration");
        }
        ds.storage = Some(sc);
    }

    fn parse_struct_or_union(&mut self) -> StructSpec {
        let kw = self.bump();
        let is_union = kw.kind == TokenKind::Union;
        let start = kw.span;
        let name = if let TokenKind::Ident(n) = &self.peek().kind {
            let n = n.clone();
            self.bump();
            Some(n)
        } else {
            None
        };
        let fields = if self.eat(&TokenKind::LBrace) {
            let mut flds = Vec::new();
            while !self.at(&TokenKind::RBrace) && !self.at(&TokenKind::Eof) {
                if self.eat(&TokenKind::Semi) {
                    continue;
                }
                let fstart = self.peek().span;
                let Some(specs) = self.parse_decl_specs(false) else {
                    let sp = self.bump().span;
                    self.diags
                        .error(sp, "expected type specifier in struct/union member");
                    continue;
                };
                let mut declarators = Vec::new();
                if !self.at(&TokenKind::Semi) {
                    loop {
                        let dstart = self.peek().span;
                        let decl = if self.at(&TokenKind::Colon) {
                            None
                        } else {
                            Some(self.parse_declarator(false))
                        };
                        let bitfield = if self.eat(&TokenKind::Colon) {
                            Some(self.parse_conditional())
                        } else {
                            None
                        };
                        let dend = self.peek().span;
                        declarators.push(StructDeclarator {
                            decl,
                            bitfield,
                            span: dstart.merge(dend),
                        });
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                    }
                }
                let end = self.expect(&TokenKind::Semi, "expected ';' after struct/union member");
                flds.push(StructFieldDecl {
                    specs,
                    declarators,
                    span: fstart.merge(end),
                });
            }
            self.expect(&TokenKind::RBrace, "expected '}' closing struct/union");
            Some(flds)
        } else {
            None
        };
        StructSpec {
            is_union,
            name,
            fields,
            span: start.merge(self.peek().span),
        }
    }

    fn parse_enum(&mut self) -> EnumSpec {
        let start = self.bump().span;
        let name = if let TokenKind::Ident(n) = &self.peek().kind {
            let n = n.clone();
            self.bump();
            Some(n)
        } else {
            None
        };
        let variants = if self.eat(&TokenKind::LBrace) {
            let mut vars = Vec::new();
            while !self.at(&TokenKind::RBrace) && !self.at(&TokenKind::Eof) {
                let vstart = self.peek().span;
                let vname = if let TokenKind::Ident(n) = &self.peek().kind {
                    let n = n.clone();
                    self.bump();
                    self.define_ordinary(&n);
                    n
                } else {
                    self.diags.error(vstart, "expected enumerator name");
                    break;
                };
                let value = if self.eat(&TokenKind::Eq) {
                    Some(self.parse_conditional())
                } else {
                    None
                };
                let vend = self.peek().span;
                vars.push(EnumVariant {
                    name: vname,
                    value,
                    span: vstart.merge(vend),
                });
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            self.expect(&TokenKind::RBrace, "expected '}' closing enum");
            Some(vars)
        } else {
            None
        };
        EnumSpec {
            name,
            variants,
            span: start.merge(self.peek().span),
        }
    }

    fn parse_type_quals(&mut self) -> TypeQuals {
        let mut q = TypeQuals::default();
        loop {
            match self.peek().kind {
                TokenKind::Const => {
                    q.is_const = true;
                    self.bump();
                }
                TokenKind::Volatile => {
                    q.is_volatile = true;
                    self.bump();
                }
                TokenKind::Restrict => {
                    q.is_restrict = true;
                    self.bump();
                }
                _ => break,
            }
        }
        q
    }

    /// Parses a full or abstract declarator.
    /// `derived` is returned in innermost-first order (`derived[0]` is what the identifier IS).
    fn parse_declarator(&mut self, allow_abstract: bool) -> Declarator {
        let start = self.peek().span;
        let mut ptrs = Vec::new();
        while self.eat(&TokenKind::Star) {
            let q = self.parse_type_quals();
            ptrs.push(DerivedDecl::Pointer(q));
        }

        // Direct declarator: identifier, `( inner_declarator )`, or empty (if abstract)
        let mut inner = if self.at(&TokenKind::LParen) && !self.is_func_param_list_start() {
            self.bump(); // `(`
            let d = self.parse_declarator(allow_abstract);
            self.expect(&TokenKind::RParen, "expected ')' in declarator");
            d
        } else if let TokenKind::Ident(name) = &self.peek().kind {
            if !allow_abstract || !self.is_typedef_name(name) {
                let n = name.clone();
                let sp = self.bump().span;
                Declarator {
                    name: Some(n),
                    derived: Vec::new(),
                    span: sp,
                }
            } else {
                Declarator {
                    name: None,
                    derived: Vec::new(),
                    span: start,
                }
            }
        } else {
            Declarator {
                name: None,
                derived: Vec::new(),
                span: start,
            }
        };

        // Postfix array `[...]` and function `(...)` suffixes apply BEFORE the outer `*` pointers!
        let mut suffixes = Vec::new();
        loop {
            if self.at(&TokenKind::LBracket) {
                let bstart = self.bump().span;
                let size = if self.at(&TokenKind::RBracket) {
                    None
                } else {
                    Some(Box::new(self.parse_assignment()))
                };
                let bend = self.expect(&TokenKind::RBracket, "expected ']' in array declarator");
                suffixes.push(DerivedDecl::Array(size, bstart.merge(bend)));
            } else if self.at(&TokenKind::LParen) {
                let fstart = self.bump().span;
                let (params, variadic, unspecified_params) = self.parse_param_list();
                let fend = self.expect(&TokenKind::RParen, "expected ')' closing parameter list");
                suffixes.push(DerivedDecl::Func {
                    params,
                    variadic,
                    unspecified_params,
                    span: fstart.merge(fend),
                });
            } else {
                break;
            }
        }

        // Combine: inner's own derived modifiers come first, then suffixes, then outer pointers (reversed so closest `*` to direct-declarator comes first).
        inner.derived.extend(suffixes);
        inner.derived.extend(ptrs.into_iter().rev());
        inner.span = start.merge(self.peek().span);
        inner
    }

    /// Distinguishes `int (int)` (function parameter list on abstract declarator)
    /// from `int (*)(int)` (grouped abstract declarator).
    fn is_func_param_list_start(&self) -> bool {
        if !self.at(&TokenKind::LParen) {
            return false;
        }
        matches!(self.peek_at(1).kind, TokenKind::RParen | TokenKind::Ellipsis)
            || self.is_type_start_at(1)
    }

    fn parse_param_list(&mut self) -> (Vec<ParamDecl>, bool, bool) {
        if self.at(&TokenKind::RParen) {
            return (Vec::new(), false, true);
        }
        let mut params = Vec::new();
        let mut variadic = false;
        loop {
            if self.eat(&TokenKind::Ellipsis) {
                variadic = true;
                break;
            }
            let pstart = self.peek().span;
            let Some(specs) = self.parse_decl_specs(true) else {
                self.diags
                    .error(pstart, "expected parameter type specifier");
                break;
            };
            let decl = if !self.at(&TokenKind::Comma) && !self.at(&TokenKind::RParen) {
                Some(self.parse_declarator(true))
            } else {
                None
            };
            let pend = self.peek().span;
            params.push(ParamDecl {
                specs,
                decl,
                span: pstart.merge(pend),
            });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        (params, variadic, false)
    }

    fn parse_type_name(&mut self) -> TypeName {
        let start = self.peek().span;
        let specs = self.parse_decl_specs(false).unwrap_or_else(|| {
            self.diags.error(start, "expected type name");
            DeclSpecs::default()
        });
        let decl = self.parse_declarator(true);
        let span = start.merge(decl.span);
        TypeName { specs, decl, span }
    }

    fn parse_initializer(&mut self) -> Init {
        if self.at(&TokenKind::LBrace) {
            let start = self.bump().span;
            let mut items = Vec::new();
            while !self.at(&TokenKind::RBrace) && !self.at(&TokenKind::Eof) {
                let istart = self.peek().span;
                let mut designators = Vec::new();
                while self.at(&TokenKind::Dot) || self.at(&TokenKind::LBracket) {
                    if self.eat(&TokenKind::Dot) {
                        let fspan = self.peek().span;
                        if let TokenKind::Ident(name) = &self.peek().kind {
                            let n = name.clone();
                            self.bump();
                            designators.push(Designator::Field(n, fspan));
                        } else {
                            self.diags
                                .error(fspan, "expected field name after '.' in designator");
                        }
                    } else if self.eat(&TokenKind::LBracket) {
                        let idx = self.parse_conditional();
                        let end = self.expect(&TokenKind::RBracket, "expected ']' in designator");
                        let sp = idx.span.merge(end);
                        designators.push(Designator::Index(idx, sp));
                    }
                }
                if !designators.is_empty() {
                    self.expect(&TokenKind::Eq, "expected '=' after initializer designator");
                }
                let init = self.parse_initializer();
                let iend = self.peek().span;
                items.push(InitItem {
                    designators,
                    init,
                    span: istart.merge(iend),
                });
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            let end = self.expect(&TokenKind::RBrace, "expected '}' closing initializer list");
            Init::List(items, start.merge(end))
        } else {
            Init::Expr(self.parse_assignment())
        }
    }

    // ---- Statements ----

    fn parse_compound_stmt(&mut self) -> Stmt {
        self.push_scope();
        let stmt = self.parse_compound_stmt_inner();
        self.pop_scope();
        stmt
    }

    fn parse_compound_stmt_inner(&mut self) -> Stmt {
        let start = self.expect(&TokenKind::LBrace, "expected '{'");
        let mut items = Vec::new();
        while !self.at(&TokenKind::RBrace) && !self.at(&TokenKind::Eof) {
            let before = self.pos;
            // Distinguish `label:` from a typedef-named declaration!
            let is_label = matches!(self.peek().kind, TokenKind::Ident(_))
                && self.peek_at(1).kind == TokenKind::Colon;
            if !is_label && self.is_type_start() {
                items.push(BlockItem::Decl(self.parse_decl_group()));
            } else {
                items.push(BlockItem::Stmt(self.parse_stmt()));
            }
            if self.pos == before {
                let sp = self.bump().span;
                self.diags.error(sp, "unexpected token in block");
            }
        }
        let end = self.expect(&TokenKind::RBrace, "expected '}'");
        Stmt {
            kind: StmtKind::Block(items),
            span: start.merge(end),
        }
    }

    fn parse_stmt(&mut self) -> Stmt {
        let start = self.peek().span;
        match &self.peek().kind {
            TokenKind::LBrace => self.parse_compound_stmt(),
            TokenKind::Semi => {
                self.bump();
                Stmt {
                    kind: StmtKind::Expr(None),
                    span: start,
                }
            }
            TokenKind::If => {
                self.bump();
                self.expect(&TokenKind::LParen, "expected '(' after 'if'");
                let cond = self.parse_expr();
                self.expect(&TokenKind::RParen, "expected ')' after if condition");
                let then_branch = Box::new(self.parse_stmt());
                let else_branch = if self.eat(&TokenKind::Else) {
                    Some(Box::new(self.parse_stmt()))
                } else {
                    None
                };
                let end = else_branch
                    .as_ref()
                    .map(|s| s.span)
                    .unwrap_or(then_branch.span);
                Stmt {
                    kind: StmtKind::If {
                        cond,
                        then_branch,
                        else_branch,
                    },
                    span: start.merge(end),
                }
            }
            TokenKind::While => {
                self.bump();
                self.expect(&TokenKind::LParen, "expected '(' after 'while'");
                let cond = self.parse_expr();
                self.expect(&TokenKind::RParen, "expected ')' after while condition");
                let body = Box::new(self.parse_stmt());
                let end = body.span;
                Stmt {
                    kind: StmtKind::While { cond, body },
                    span: start.merge(end),
                }
            }
            TokenKind::Do => {
                self.bump();
                let body = Box::new(self.parse_stmt());
                self.expect(&TokenKind::While, "expected 'while' after 'do' body");
                self.expect(&TokenKind::LParen, "expected '(' after 'while'");
                let cond = self.parse_expr();
                self.expect(&TokenKind::RParen, "expected ')' after do-while condition");
                let end = self.expect(&TokenKind::Semi, "expected ';' after do-while");
                Stmt {
                    kind: StmtKind::DoWhile { body, cond },
                    span: start.merge(end),
                }
            }
            TokenKind::For => {
                self.bump();
                self.expect(&TokenKind::LParen, "expected '(' after 'for'");
                self.push_scope();
                let init = if self.eat(&TokenKind::Semi) {
                    None
                } else if self.is_type_start() {
                    Some(ForInit::Decl(self.parse_decl_group()))
                } else {
                    let e = self.parse_expr();
                    self.expect(&TokenKind::Semi, "expected ';' after for initializer");
                    Some(ForInit::Expr(e))
                };
                let cond = if self.at(&TokenKind::Semi) {
                    None
                } else {
                    Some(self.parse_expr())
                };
                self.expect(&TokenKind::Semi, "expected ';' after for condition");
                let step = if self.at(&TokenKind::RParen) {
                    None
                } else {
                    Some(self.parse_expr())
                };
                self.expect(&TokenKind::RParen, "expected ')' after for header");
                let body = Box::new(self.parse_stmt());
                self.pop_scope();
                let end = body.span;
                Stmt {
                    kind: StmtKind::For {
                        init,
                        cond,
                        step,
                        body,
                    },
                    span: start.merge(end),
                }
            }
            TokenKind::Switch => {
                self.bump();
                self.expect(&TokenKind::LParen, "expected '(' after 'switch'");
                let cond = self.parse_expr();
                self.expect(&TokenKind::RParen, "expected ')' after switch expression");
                let body = Box::new(self.parse_stmt());
                let end = body.span;
                Stmt {
                    kind: StmtKind::Switch { cond, body },
                    span: start.merge(end),
                }
            }
            TokenKind::Case => {
                self.bump();
                let expr = self.parse_conditional();
                self.expect(&TokenKind::Colon, "expected ':' after case expression");
                let body = Box::new(self.parse_stmt());
                let end = body.span;
                Stmt {
                    kind: StmtKind::Case { expr, body },
                    span: start.merge(end),
                }
            }
            TokenKind::Default => {
                self.bump();
                self.expect(&TokenKind::Colon, "expected ':' after 'default'");
                let body = Box::new(self.parse_stmt());
                let end = body.span;
                Stmt {
                    kind: StmtKind::Default { body },
                    span: start.merge(end),
                }
            }
            TokenKind::Goto => {
                self.bump();
                let name = if let TokenKind::Ident(n) = &self.peek().kind {
                    let n = n.clone();
                    self.bump();
                    n
                } else {
                    self.diags.error(self.peek().span, "expected label after 'goto'");
                    String::new()
                };
                let end = self.expect(&TokenKind::Semi, "expected ';' after goto");
                Stmt {
                    kind: StmtKind::Goto(name),
                    span: start.merge(end),
                }
            }
            TokenKind::Break => {
                self.bump();
                let end = self.expect(&TokenKind::Semi, "expected ';' after 'break'");
                Stmt {
                    kind: StmtKind::Break,
                    span: start.merge(end),
                }
            }
            TokenKind::Continue => {
                self.bump();
                let end = self.expect(&TokenKind::Semi, "expected ';' after 'continue'");
                Stmt {
                    kind: StmtKind::Continue,
                    span: start.merge(end),
                }
            }
            TokenKind::Return => {
                self.bump();
                let expr = if self.at(&TokenKind::Semi) {
                    None
                } else {
                    Some(self.parse_expr())
                };
                let end = self.expect(&TokenKind::Semi, "expected ';' after return");
                Stmt {
                    kind: StmtKind::Return(expr),
                    span: start.merge(end),
                }
            }
            TokenKind::Asm => {
                self.bump();
                // Allow optional `volatile` qualifier: `__asm__ volatile ("...")`
                let _ = self.eat(&TokenKind::Volatile);
                self.expect(&TokenKind::LParen, "expected '(' after __asm__");
                let text = if let TokenKind::StringLit(bytes) = &self.peek().kind {
                    let s = String::from_utf8_lossy(bytes).into_owned();
                    self.bump();
                    s
                } else {
                    self.diags
                        .error(self.peek().span, "expected string literal in __asm__(...)");
                    String::new()
                };
                self.expect(&TokenKind::RParen, "expected ')' after __asm__ string");
                let end = self.expect(&TokenKind::Semi, "expected ';' after __asm__(...)");
                Stmt {
                    kind: StmtKind::InlineAsm(text),
                    span: start.merge(end),
                }
            }
            TokenKind::Ident(name) if self.peek_at(1).kind == TokenKind::Colon => {
                let n = name.clone();
                self.bump();
                self.bump(); // `:`
                let body = Box::new(self.parse_stmt());
                let end = body.span;
                Stmt {
                    kind: StmtKind::Label { name: n, body },
                    span: start.merge(end),
                }
            }
            _ => {
                let expr = self.parse_expr();
                let end = self.expect(&TokenKind::Semi, "expected ';' after expression");
                Stmt {
                    kind: StmtKind::Expr(Some(expr)),
                    span: start.merge(end),
                }
            }
        }
    }

    // ---- Expressions ----

    fn parse_expr(&mut self) -> Expr {
        let mut lhs = self.parse_assignment();
        while self.eat(&TokenKind::Comma) {
            let rhs = self.parse_assignment();
            let span = lhs.span.merge(rhs.span);
            lhs = Expr {
                kind: ExprKind::Comma {
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            };
        }
        lhs
    }

    fn parse_assignment(&mut self) -> Expr {
        let lhs = self.parse_conditional();
        let op = match self.peek().kind {
            TokenKind::Eq => Some(AssignOp::Assign),
            TokenKind::PlusEq => Some(AssignOp::AddAssign),
            TokenKind::MinusEq => Some(AssignOp::SubAssign),
            TokenKind::StarEq => Some(AssignOp::MulAssign),
            TokenKind::SlashEq => Some(AssignOp::DivAssign),
            TokenKind::PercentEq => Some(AssignOp::ModAssign),
            TokenKind::ShlEq => Some(AssignOp::ShlAssign),
            TokenKind::ShrEq => Some(AssignOp::ShrAssign),
            TokenKind::AmpEq => Some(AssignOp::AndAssign),
            TokenKind::CaretEq => Some(AssignOp::XorAssign),
            TokenKind::PipeEq => Some(AssignOp::OrAssign),
            _ => None,
        };
        if let Some(op) = op {
            self.bump();
            let rhs = self.parse_assignment();
            let span = lhs.span.merge(rhs.span);
            Expr {
                kind: ExprKind::Assign {
                    op,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            }
        } else {
            lhs
        }
    }

    fn parse_conditional(&mut self) -> Expr {
        let cond = self.parse_binary(1);
        if self.eat(&TokenKind::Question) {
            let then_expr = self.parse_expr();
            self.expect(&TokenKind::Colon, "expected ':' in ternary expression");
            let else_expr = self.parse_conditional();
            let span = cond.span.merge(else_expr.span);
            Expr {
                kind: ExprKind::Ternary {
                    cond: Box::new(cond),
                    then_expr: Box::new(then_expr),
                    else_expr: Box::new(else_expr),
                },
                span,
            }
        } else {
            cond
        }
    }

    fn parse_binary(&mut self, min_prec: u8) -> Expr {
        let mut lhs = self.parse_cast();
        loop {
            let Some((op, prec)) = binary_op_prec(&self.peek().kind) else {
                break;
            };
            if prec < min_prec {
                break;
            }
            self.bump();
            let rhs = self.parse_binary(prec + 1);
            let span = lhs.span.merge(rhs.span);
            lhs = Expr {
                kind: ExprKind::Binary {
                    op,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            };
        }
        lhs
    }

    fn parse_cast(&mut self) -> Expr {
        if self.at(&TokenKind::LParen) && self.is_type_name_start(1) {
            let save = self.pos;
            let start = self.bump().span;
            let ty = self.parse_type_name();
            if self.eat(&TokenKind::RParen) {
                // C99 compound literal: `(type_name) { init-list }`
                if self.at(&TokenKind::LBrace) {
                    if let Init::List(items, list_span) = self.parse_initializer() {
                        let base = Expr {
                            kind: ExprKind::CompoundLit { ty, items },
                            span: start.merge(list_span),
                        };
                        return self.parse_postfix_tail(base);
                    }
                }
                let expr = self.parse_cast();
                let span = start.merge(expr.span);
                return Expr {
                    kind: ExprKind::Cast {
                        ty,
                        expr: Box::new(expr),
                    },
                    span,
                };
            }
            self.pos = save;
        }
        self.parse_unary()
    }

    fn parse_unary(&mut self) -> Expr {
        let start = self.peek().span;
        match self.peek().kind {
            TokenKind::PlusPlus => {
                self.bump();
                let expr = self.parse_unary();
                let span = start.merge(expr.span);
                Expr {
                    kind: ExprKind::Unary {
                        op: UnaryOp::PreInc,
                        expr: Box::new(expr),
                    },
                    span,
                }
            }
            TokenKind::MinusMinus => {
                self.bump();
                let expr = self.parse_unary();
                let span = start.merge(expr.span);
                Expr {
                    kind: ExprKind::Unary {
                        op: UnaryOp::PreDec,
                        expr: Box::new(expr),
                    },
                    span,
                }
            }
            TokenKind::Plus
            | TokenKind::Minus
            | TokenKind::Tilde
            | TokenKind::Bang
            | TokenKind::Star
            | TokenKind::Amp => {
                let op = match self.bump().kind {
                    TokenKind::Plus => UnaryOp::Plus,
                    TokenKind::Minus => UnaryOp::Neg,
                    TokenKind::Tilde => UnaryOp::BitNot,
                    TokenKind::Bang => UnaryOp::LogNot,
                    TokenKind::Star => UnaryOp::Deref,
                    TokenKind::Amp => UnaryOp::AddrOf,
                    _ => unreachable!(),
                };
                let expr = self.parse_cast();
                let span = start.merge(expr.span);
                Expr {
                    kind: ExprKind::Unary {
                        op,
                        expr: Box::new(expr),
                    },
                    span,
                }
            }
            TokenKind::Sizeof => {
                self.bump();
                if self.at(&TokenKind::LParen) && self.is_type_name_start(1) {
                    self.bump();
                    let ty = self.parse_type_name();
                    let end = self.expect(&TokenKind::RParen, "expected ')' after sizeof(type)");
                    Expr {
                        kind: ExprKind::SizeofType(ty),
                        span: start.merge(end),
                    }
                } else {
                    let expr = self.parse_unary();
                    let span = start.merge(expr.span);
                    Expr {
                        kind: ExprKind::SizeofExpr(Box::new(expr)),
                        span,
                    }
                }
            }
            _ => self.parse_postfix(),
        }
    }

    fn parse_postfix(&mut self) -> Expr {
        let base = self.parse_primary();
        self.parse_postfix_tail(base)
    }

    fn parse_postfix_tail(&mut self, mut expr: Expr) -> Expr {
        loop {
            match self.peek().kind {
                TokenKind::LBracket => {
                    self.bump();
                    let index = self.parse_expr();
                    let end = self.expect(&TokenKind::RBracket, "expected ']'");
                    let span = expr.span.merge(end);
                    expr = Expr {
                        kind: ExprKind::Index {
                            base: Box::new(expr),
                            index: Box::new(index),
                        },
                        span,
                    };
                }
                TokenKind::LParen => {
                    self.bump();
                    let mut args = Vec::new();
                    if !self.at(&TokenKind::RParen) {
                        loop {
                            args.push(self.parse_assignment());
                            if !self.eat(&TokenKind::Comma) {
                                break;
                            }
                        }
                    }
                    let end = self.expect(&TokenKind::RParen, "expected ')' after call arguments");
                    let span = expr.span.merge(end);
                    expr = Expr {
                        kind: ExprKind::Call {
                            callee: Box::new(expr),
                            args,
                        },
                        span,
                    };
                }
                TokenKind::Dot => {
                    self.bump();
                    let fspan = self.peek().span;
                    let field = if let TokenKind::Ident(n) = &self.peek().kind {
                        let n = n.clone();
                        self.bump();
                        n
                    } else {
                        self.diags.error(fspan, "expected field name after '.'");
                        String::new()
                    };
                    let span = expr.span.merge(fspan);
                    expr = Expr {
                        kind: ExprKind::Member {
                            base: Box::new(expr),
                            field,
                        },
                        span,
                    };
                }
                TokenKind::Arrow => {
                    self.bump();
                    let fspan = self.peek().span;
                    let field = if let TokenKind::Ident(n) = &self.peek().kind {
                        let n = n.clone();
                        self.bump();
                        n
                    } else {
                        self.diags.error(fspan, "expected field name after '->'");
                        String::new()
                    };
                    let span = expr.span.merge(fspan);
                    expr = Expr {
                        kind: ExprKind::PtrMember {
                            base: Box::new(expr),
                            field,
                        },
                        span,
                    };
                }
                TokenKind::PlusPlus => {
                    let end = self.bump().span;
                    let span = expr.span.merge(end);
                    expr = Expr {
                        kind: ExprKind::PostInc(Box::new(expr)),
                        span,
                    };
                }
                TokenKind::MinusMinus => {
                    let end = self.bump().span;
                    let span = expr.span.merge(end);
                    expr = Expr {
                        kind: ExprKind::PostDec(Box::new(expr)),
                        span,
                    };
                }
                _ => break,
            }
        }
        expr
    }

    fn parse_primary(&mut self) -> Expr {
        let tok = self.peek().clone();
        match tok.kind {
            TokenKind::IntLit {
                value,
                suffix,
                base,
            } => {
                self.bump();
                Expr {
                    kind: ExprKind::IntLit {
                        value,
                        suffix,
                        base,
                    },
                    span: tok.span,
                }
            }
            TokenKind::FloatLit(s) => {
                self.bump();
                Expr {
                    kind: ExprKind::FloatLit(s),
                    span: tok.span,
                }
            }
            TokenKind::CharLit(c) => {
                self.bump();
                Expr {
                    kind: ExprKind::CharLit(c),
                    span: tok.span,
                }
            }
            TokenKind::StringLit(bytes) => {
                self.bump();
                Expr {
                    kind: ExprKind::StringLit(bytes),
                    span: tok.span,
                }
            }
            TokenKind::Ident(name) => {
                self.bump();
                Expr {
                    kind: ExprKind::Ident(name),
                    span: tok.span,
                }
            }
            TokenKind::LParen => {
                self.bump();
                let inner = self.parse_expr();
                let end = self.expect(&TokenKind::RParen, "expected ')'");
                Expr {
                    kind: inner.kind,
                    span: tok.span.merge(end),
                }
            }
            TokenKind::BuiltinVaStart => {
                self.bump();
                self.expect(&TokenKind::LParen, "expected '(' after __builtin_va_start");
                let ap = self.parse_assignment();
                self.expect(&TokenKind::Comma, "expected ',' in __builtin_va_start");
                let last_param = if let TokenKind::Ident(n) = &self.peek().kind {
                    let n = n.clone();
                    self.bump();
                    n
                } else {
                    self.diags
                        .error(self.peek().span, "expected parameter name in __builtin_va_start");
                    String::new()
                };
                let end = self.expect(&TokenKind::RParen, "expected ')' after __builtin_va_start");
                Expr {
                    kind: ExprKind::BuiltinVaStart {
                        ap: Box::new(ap),
                        last_param,
                    },
                    span: tok.span.merge(end),
                }
            }
            TokenKind::BuiltinOffsetof => {
                self.bump();
                self.expect(&TokenKind::LParen, "expected '(' after __builtin_offsetof");
                let ty = self.parse_type_name();
                self.expect(&TokenKind::Comma, "expected ',' in __builtin_offsetof");
                let mut steps = Vec::new();
                if let TokenKind::Ident(n) = &self.peek().kind {
                    let sp = self.bump().span;
                    steps.push(OffsetofStep::Field(n.clone(), sp));
                } else {
                    self.diags
                        .error(self.peek().span, "expected field name in __builtin_offsetof");
                }
                loop {
                    if self.eat(&TokenKind::Dot) {
                        if let TokenKind::Ident(n) = &self.peek().kind {
                            let sp = self.bump().span;
                            steps.push(OffsetofStep::Field(n.clone(), sp));
                        } else {
                            self.diags
                                .error(self.peek().span, "expected field name after '.'");
                            break;
                        }
                    } else if self.eat(&TokenKind::LBracket) {
                        let idx = self.parse_expr();
                        let end = self.expect(&TokenKind::RBracket, "expected ']'");
                        let sp = idx.span.merge(end);
                        steps.push(OffsetofStep::Index(idx, sp));
                    } else {
                        break;
                    }
                }
                let end = self.expect(&TokenKind::RParen, "expected ')' after __builtin_offsetof");
                Expr {
                    kind: ExprKind::BuiltinOffsetof { ty, steps },
                    span: tok.span.merge(end),
                }
            }
            _ => {
                self.diags.error(tok.span, "expected expression");
                if !self.at(&TokenKind::Eof) {
                    self.bump();
                }
                Expr {
                    kind: ExprKind::IntLit {
                        value: 0,
                        suffix: crate::frontend::token::IntSuffix::None,
                        base: crate::frontend::token::IntBase::Dec,
                    },
                    span: tok.span,
                }
            }
        }
    }
}

fn binary_op_prec(kind: &TokenKind) -> Option<(BinaryOp, u8)> {
    Some(match kind {
        TokenKind::PipePipe => (BinaryOp::LogOr, 1),
        TokenKind::AmpAmp => (BinaryOp::LogAnd, 2),
        TokenKind::Pipe => (BinaryOp::BitOr, 3),
        TokenKind::Caret => (BinaryOp::BitXor, 4),
        TokenKind::Amp => (BinaryOp::BitAnd, 5),
        TokenKind::EqEq => (BinaryOp::Eq, 6),
        TokenKind::BangEq => (BinaryOp::Ne, 6),
        TokenKind::Lt => (BinaryOp::Lt, 7),
        TokenKind::Le => (BinaryOp::Le, 7),
        TokenKind::Gt => (BinaryOp::Gt, 7),
        TokenKind::Ge => (BinaryOp::Ge, 7),
        TokenKind::Shl => (BinaryOp::Shl, 8),
        TokenKind::Shr => (BinaryOp::Shr, 8),
        TokenKind::Plus => (BinaryOp::Add, 9),
        TokenKind::Minus => (BinaryOp::Sub, 9),
        TokenKind::Star => (BinaryOp::Mul, 10),
        TokenKind::Slash => (BinaryOp::Div, 10),
        TokenKind::Percent => (BinaryOp::Mod, 10),
        _ => return None,
    })
}
