pub mod expr;
pub mod lexer;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::diag::{DiagBag, FileId, SourceMap, Span};
use crate::pp::expr::eval_pp_expr;
use crate::pp::lexer::{lex_pp, PpToken, PpTokenKind};

#[derive(Debug, Clone)]
pub struct PpConfig {
    pub include_dirs: Vec<PathBuf>,
    pub sys_include_dirs: Vec<PathBuf>,
    pub defines: Vec<(String, Option<String>)>,
    pub undefs: Vec<String>,
    pub max_include_depth: usize,
}

impl Default for PpConfig {
    fn default() -> Self {
        Self {
            include_dirs: Vec::new(),
            sys_include_dirs: Vec::new(),
            defines: Vec::new(),
            undefs: Vec::new(),
            max_include_depth: 128,
        }
    }
}

#[derive(Debug, Clone)]
enum MacroDef {
    Object {
        body: Vec<PpToken>,
    },
    Function {
        params: Vec<String>,
        variadic: bool,
        body: Vec<PpToken>,
    },
}

#[derive(Debug, Clone, Copy)]
struct CondFrame {
    parent_active: bool,
    branch_taken: bool,
    cur_active: bool,
    seen_else: bool,
    span: Span,
}

pub struct Preprocessor<'a> {
    config: PpConfig,
    sm: &'a mut SourceMap,
    diags: &'a mut DiagBag,
    macros: HashMap<String, MacroDef>,
    pragma_once: HashSet<PathBuf>,
    include_depth: usize,
}

impl<'a> Preprocessor<'a> {
    pub fn new(config: PpConfig, sm: &'a mut SourceMap, diags: &'a mut DiagBag) -> Self {
        let mut pp = Self {
            config: config.clone(),
            sm,
            diags,
            macros: HashMap::new(),
            pragma_once: HashSet::new(),
            include_depth: 0,
        };
        pp.install_predefined();
        for (name, val) in &config.defines {
            let body_str = val.as_deref().unwrap_or("1");
            let fid = pp.sm.add_file("<command-line>", body_str);
            let mut toks = lex_pp(body_str, fid, pp.diags);
            toks.retain(|t| t.kind != PpTokenKind::Newline);
            pp.macros.insert(name.clone(), MacroDef::Object { body: toks });
        }
        for name in &config.undefs {
            pp.macros.remove(name);
        }
        pp
    }

    fn install_predefined(&mut self) {
        let builtins = [
            ("__CHIP16__", "1"),
            ("__CC16__", "1"),
            ("__STDC__", "1"),
            ("__STDC_VERSION__", "199901L"),
            ("__STDC_HOSTED__", "0"),
        ];
        for (name, val) in builtins {
            let fid = self.sm.add_file("<built-in>", val);
            let mut toks = lex_pp(val, fid, self.diags);
            toks.retain(|t| t.kind != PpTokenKind::Newline);
            self.macros
                .insert(name.to_string(), MacroDef::Object { body: toks });
        }
    }

    pub fn preprocess_file(&mut self, path: &Path) -> Vec<PpToken> {
        let content = match fs::read_to_string(path) {
            Ok(c) => c,
            Err(e) => {
                self.diags.error(
                    Span::DUMMY,
                    format!("cannot read '{}': {}", path.display(), e),
                );
                return Vec::new();
            }
        };
        let fid = self.sm.add_file(path.display().to_string(), content);
        self.preprocess_file_id(fid, path.parent())
    }

    pub fn preprocess_str(&mut self, name: &str, content: &str, base_dir: Option<&Path>) -> Vec<PpToken> {
        let fid = self.sm.add_file(name, content);
        self.preprocess_file_id(fid, base_dir)
    }

    fn preprocess_file_id(&mut self, fid: FileId, cur_dir: Option<&Path>) -> Vec<PpToken> {
        let src = self.sm.file(fid).unwrap().content.clone();
        let raw_tokens = lex_pp(&src, fid, self.diags);
        self.process_stream(&raw_tokens, fid, cur_dir)
    }

    fn process_stream(
        &mut self,
        tokens: &[PpToken],
        cur_file: FileId,
        cur_dir: Option<&Path>,
    ) -> Vec<PpToken> {
        let mut out = Vec::new();
        let mut cond_stack: Vec<CondFrame> = Vec::new();
        let mut i = 0;

        while i < tokens.len() {
            let active = cond_stack.last().map_or(true, |c| c.cur_active);
            let tok = &tokens[i];

            if tok.at_bol && tok.is_punct("#") {
                let hash_span = tok.span;
                i += 1;
                let line_start = i;
                while i < tokens.len() && tokens[i].kind != PpTokenKind::Newline {
                    i += 1;
                }
                let line = &tokens[line_start..i];
                if i < tokens.len() && tokens[i].kind == PpTokenKind::Newline {
                    i += 1;
                }
                self.handle_directive(line, hash_span, &mut cond_stack, cur_file, cur_dir, &mut out);
                continue;
            }

            if !active {
                i += 1;
                continue;
            }

            if tok.kind == PpTokenKind::Newline {
                i += 1;
                continue;
            }

            // Collect a run of non-directive tokens up to the next line starting with `#`,
            // so function-like macro invocations can span multiple lines!
            let chunk_start = i;
            while i < tokens.len() {
                if tokens[i].at_bol && tokens[i].is_punct("#") {
                    break;
                }
                i += 1;
            }
            let chunk: Vec<PpToken> = tokens[chunk_start..i]
                .iter()
                .filter(|t| t.kind != PpTokenKind::Newline)
                .cloned()
                .collect();
            let expanded = self.expand_tokens(&chunk);
            out.extend(expanded);
        }

        for frame in cond_stack {
            self.diags
                .error(frame.span, "unterminated conditional directive");
        }

        out
    }

    fn handle_directive(
        &mut self,
        line: &[PpToken],
        hash_span: Span,
        cond_stack: &mut Vec<CondFrame>,
        cur_file: FileId,
        cur_dir: Option<&Path>,
        out: &mut Vec<PpToken>,
    ) {
        let Some(first) = line.first() else {
            return; // empty `#` directive
        };
        if first.kind != PpTokenKind::Ident {
            if cond_stack.last().map_or(true, |c| c.cur_active) {
                self.diags.error(
                    first.span,
                    format!("invalid preprocessing directive '#{}'", first.text),
                );
            }
            return;
        }
        let dir = first.text.as_str();
        let rest = &line[1..];
        let parent_active = cond_stack.last().map_or(true, |c| c.cur_active);

        match dir {
            "ifdef" | "ifndef" => {
                let cond = if !parent_active {
                    false
                } else if let Some(ident) = rest.first().filter(|t| t.kind == PpTokenKind::Ident) {
                    let is_def = self.is_defined(&ident.text);
                    if dir == "ifdef" { is_def } else { !is_def }
                } else {
                    self.diags.error(first.span, format!("expected macro name after #{}", dir));
                    false
                };
                cond_stack.push(CondFrame {
                    parent_active,
                    branch_taken: cond,
                    cur_active: parent_active && cond,
                    seen_else: false,
                    span: hash_span,
                });
                return;
            }
            "if" => {
                let cond = if parent_active {
                    self.eval_if_line(rest, first.span)
                } else {
                    false
                };
                cond_stack.push(CondFrame {
                    parent_active,
                    branch_taken: cond,
                    cur_active: parent_active && cond,
                    seen_else: false,
                    span: hash_span,
                });
                return;
            }
            "elif" => {
                let Some(top) = cond_stack.last_mut() else {
                    self.diags.error(hash_span, "#elif without matching #if");
                    return;
                };
                if top.seen_else {
                    self.diags.error(hash_span, "#elif after #else");
                    return;
                }
                if !top.parent_active || top.branch_taken {
                    top.cur_active = false;
                } else {
                    let p_active = top.parent_active;
                    let cond = self.eval_if_line(rest, first.span);
                    let top = cond_stack.last_mut().unwrap();
                    top.branch_taken = cond;
                    top.cur_active = p_active && cond;
                }
                return;
            }
            "else" => {
                let Some(top) = cond_stack.last_mut() else {
                    self.diags.error(hash_span, "#else without matching #if");
                    return;
                };
                if top.seen_else {
                    self.diags.error(hash_span, "duplicate #else");
                    return;
                }
                top.seen_else = true;
                top.cur_active = top.parent_active && !top.branch_taken;
                top.branch_taken = true;
                return;
            }
            "endif" => {
                if cond_stack.pop().is_none() {
                    self.diags.error(hash_span, "#endif without matching #if");
                }
                return;
            }
            _ => {}
        }

        if !parent_active {
            return;
        }

        match dir {
            "define" => self.handle_define(rest, first.span),
            "undef" => {
                if let Some(ident) = rest.first().filter(|t| t.kind == PpTokenKind::Ident) {
                    self.macros.remove(&ident.text);
                } else {
                    self.diags.error(first.span, "expected macro name after #undef");
                }
            }
            "include" => self.handle_include(rest, first.span, cur_dir, out),
            "pragma" => {
                if rest.first().map_or(false, |t| t.is_ident("once")) {
                    if let Some(f) = self.sm.file(cur_file) {
                        let p = PathBuf::from(&f.name);
                        let key = fs::canonicalize(&p).unwrap_or(p);
                        self.pragma_once.insert(key);
                    }
                }
            }
            "error" => {
                let msg = render_tokens(rest);
                self.diags.error(hash_span, format!("#error {}", msg.trim()));
            }
            "warning" => {
                let msg = render_tokens(rest);
                self.diags.warning(hash_span, format!("#warning {}", msg.trim()));
            }
            "line" => {
                // Recognized and accepted cleanly
            }
            _ => {
                self.diags.error(
                    first.span,
                    format!("unknown preprocessing directive '#{}'", dir),
                );
            }
        }
    }

    fn is_defined(&self, name: &str) -> bool {
        matches!(name, "__LINE__" | "__FILE__") || self.macros.contains_key(name)
    }

    fn eval_if_line(&mut self, line: &[PpToken], dir_span: Span) -> bool {
        // First replace `defined(X)` and `defined X` before macro-expanding the remaining tokens.
        let mut pre = Vec::new();
        let mut i = 0;
        while i < line.len() {
            if line[i].is_ident("defined") {
                let dspan = line[i].span;
                i += 1;
                let has_paren = line.get(i).map_or(false, |t| t.is_punct("("));
                if has_paren {
                    i += 1;
                }
                let val = if let Some(ident) = line.get(i).filter(|t| t.kind == PpTokenKind::Ident)
                {
                    let d = self.is_defined(&ident.text);
                    i += 1;
                    d
                } else {
                    self.diags
                        .error(dspan, "expected macro identifier after 'defined'");
                    false
                };
                if has_paren {
                    if line.get(i).map_or(false, |t| t.is_punct(")")) {
                        i += 1;
                    } else {
                        self.diags.error(dspan, "expected ')' after defined(identifier)");
                    }
                }
                pre.push(PpToken::new(
                    PpTokenKind::Number,
                    if val { "1" } else { "0" },
                    dspan,
                    true,
                    false,
                ));
            } else {
                pre.push(line[i].clone());
                i += 1;
            }
        }
        let expanded = self.expand_tokens(&pre);
        eval_pp_expr(&expanded, self.diags, dir_span)
    }

    fn handle_define(&mut self, rest: &[PpToken], dir_span: Span) {
        let Some(name_tok) = rest.first().filter(|t| t.kind == PpTokenKind::Ident) else {
            self.diags.error(dir_span, "expected macro name after #define");
            return;
        };
        let name = name_tok.text.clone();
        // Function-like macro ONLY if `(` immediately follows macro name with NO whitespace!
        if rest.get(1).map_or(false, |t| t.is_punct("(") && !t.leading_space) {
            let mut params = Vec::new();
            let mut variadic = false;
            let mut i = 2;
            let mut closed = false;
            while i < rest.len() {
                if rest[i].is_punct(")") {
                    i += 1;
                    closed = true;
                    break;
                }
                if rest[i].is_punct("...") {
                    variadic = true;
                    i += 1;
                    if rest.get(i).map_or(false, |t| t.is_punct(")")) {
                        i += 1;
                        closed = true;
                        break;
                    } else {
                        self.diags
                            .error(rest[i.min(rest.len() - 1)].span, "expected ')' after '...'");
                        return;
                    }
                }
                if rest[i].kind != PpTokenKind::Ident {
                    self.diags
                        .error(rest[i].span, "expected parameter name in macro definition");
                    return;
                }
                params.push(rest[i].text.clone());
                i += 1;
                if rest.get(i).map_or(false, |t| t.is_punct(",")) {
                    i += 1;
                } else if rest.get(i).map_or(false, |t| t.is_punct(")")) {
                    i += 1;
                    closed = true;
                    break;
                } else {
                    self.diags.error(dir_span, "expected ',' or ')' in macro parameter list");
                    return;
                }
            }
            if !closed {
                self.diags.error(dir_span, "unterminated macro parameter list");
                return;
            }
            let body = rest[i..].to_vec();
            self.macros.insert(
                name,
                MacroDef::Function {
                    params,
                    variadic,
                    body,
                },
            );
        } else {
            let body = rest[1..].to_vec();
            self.macros.insert(name, MacroDef::Object { body });
        }
    }

    fn handle_include(
        &mut self,
        rest: &[PpToken],
        dir_span: Span,
        cur_dir: Option<&Path>,
        out: &mut Vec<PpToken>,
    ) {
        if rest.is_empty() {
            self.diags.error(dir_span, "expected filename after #include");
            return;
        }
        let parsed = self.parse_include_target(rest).or_else(|| {
            let expanded = self.expand_tokens(rest);
            self.parse_include_target(&expanded)
        });
        let Some((header, is_angled)) = parsed else {
            self.diags.error(dir_span, "malformed #include filename");
            return;
        };

        if self.include_depth >= self.config.max_include_depth {
            self.diags.error(
                dir_span,
                format!("maximum #include nesting depth ({}) exceeded", self.config.max_include_depth),
            );
            return;
        }

        let Some(resolved) = self.resolve_include(&header, is_angled, cur_dir) else {
            self.diags.error(
                dir_span,
                format!("include file '{}' not found", header),
            );
            return;
        };

        let canon = fs::canonicalize(&resolved).unwrap_or_else(|_| resolved.clone());
        if self.pragma_once.contains(&canon) {
            return;
        }

        self.include_depth += 1;
        let toks = self.preprocess_file(&resolved);
        self.include_depth -= 1;
        out.extend(toks);
    }

    fn parse_include_target(&self, toks: &[PpToken]) -> Option<(String, bool)> {
        if toks.is_empty() {
            return None;
        }
        if toks[0].kind == PpTokenKind::StringLit {
            let inner = toks[0]
                .text
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))?;
            return Some((inner.to_string(), false));
        }
        if toks[0].is_punct("<") {
            let mut name = String::new();
            for (idx, t) in toks.iter().enumerate().skip(1) {
                if t.is_punct(">") {
                    return Some((name, true));
                }
                if idx > 1 && t.leading_space {
                    name.push(' ');
                }
                name.push_str(&t.text);
            }
        }
        None
    }

    fn resolve_include(&self, header: &str, is_angled: bool, cur_dir: Option<&Path>) -> Option<PathBuf> {
        let p = Path::new(header);
        if p.is_absolute() && p.is_file() {
            return Some(p.to_path_buf());
        }
        if !is_angled {
            if let Some(dir) = cur_dir {
                let cand = dir.join(header);
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
        for dir in &self.config.include_dirs {
            let cand = dir.join(header);
            if cand.is_file() {
                return Some(cand);
            }
        }
        for dir in &self.config.sys_include_dirs {
            let cand = dir.join(header);
            if cand.is_file() {
                return Some(cand);
            }
        }
        None
    }

    /// Expand macros in a token stream using blue-paint hide sets.
    fn expand_tokens(&mut self, input: &[PpToken]) -> Vec<PpToken> {
        let mut out = Vec::new();
        let mut work: Vec<PpToken> = input.iter().rev().cloned().collect();

        while let Some(tok) = work.pop() {
            if tok.kind != PpTokenKind::Ident {
                out.push(tok);
                continue;
            }

            if tok.text == "__LINE__" {
                let root = self.root_span(tok.span);
                let line = self
                    .sm
                    .file(root.file)
                    .map(|f| f.line_col(root.start).0)
                    .unwrap_or(1);
                out.push(PpToken::new(
                    PpTokenKind::Number,
                    line.to_string(),
                    tok.span,
                    tok.leading_space,
                    tok.at_bol,
                ));
                continue;
            }

            if tok.text == "__FILE__" {
                let root = self.root_span(tok.span);
                let fname = self
                    .sm
                    .file(root.file)
                    .map(|f| f.name.clone())
                    .unwrap_or_else(|| "<unknown>".to_string());
                let escaped = fname.replace('\\', "\\\\").replace('"', "\\\"");
                out.push(PpToken::new(
                    PpTokenKind::StringLit,
                    format!("\"{}\"", escaped),
                    tok.span,
                    tok.leading_space,
                    tok.at_bol,
                ));
                continue;
            }

            if tok.hide_set.contains(&tok.text) {
                out.push(tok);
                continue;
            }

            let Some(def) = self.macros.get(&tok.text).cloned() else {
                out.push(tok);
                continue;
            };

            match def {
                MacroDef::Object { body } => {
                    let exp_id = self.sm.add_expansion(tok.span);
                    let mut hs = tok.hide_set.clone();
                    hs.insert(tok.text.clone());
                    let pasted = self.apply_pasting(&body, tok.span);
                    for (idx, mut t) in pasted.into_iter().enumerate().rev() {
                        t.hide_set.extend(hs.iter().cloned());
                        t.span = t.span.with_expansion(exp_id);
                        if idx == 0 {
                            t.leading_space = tok.leading_space;
                            t.at_bol = tok.at_bol;
                        }
                        work.push(t);
                    }
                }
                MacroDef::Function {
                    params,
                    variadic,
                    body,
                } => {
                    if !work.last().map_or(false, |t| t.is_punct("(")) {
                        // Function-like macro not followed by `(` is NOT expanded!
                        out.push(tok);
                        continue;
                    }
                    // Consume `(`
                    work.pop();
                    let Some((args, rparen_hs)) = self.collect_macro_args(&mut work, tok.span, &params, variadic) else {
                        continue;
                    };
                    let exp_id = self.sm.add_expansion(tok.span);
                    let mut hs: BTreeSet<String> = tok
                        .hide_set
                        .intersection(&rparen_hs)
                        .cloned()
                        .collect();
                    hs.insert(tok.text.clone());

                    let subst = self.substitute_function_macro(&body, &params, variadic, &args, tok.span);
                    for (idx, mut t) in subst.into_iter().enumerate().rev() {
                        t.hide_set.extend(hs.iter().cloned());
                        t.span = t.span.with_expansion(exp_id);
                        if idx == 0 {
                            t.leading_space = tok.leading_space;
                            t.at_bol = tok.at_bol;
                        }
                        work.push(t);
                    }
                }
            }
        }

        out
    }

    fn root_span(&self, mut span: Span) -> Span {
        let mut depth = 0;
        while let Some(parent) = self.sm.expansion_parent(span.exp) {
            span = parent;
            depth += 1;
            if depth >= 32 {
                break;
            }
        }
        span
    }

    fn collect_macro_args(
        &mut self,
        work: &mut Vec<PpToken>,
        call_span: Span,
        params: &[String],
        variadic: bool,
    ) -> Option<(Vec<Vec<PpToken>>, BTreeSet<String>)> {
        let mut raw_args: Vec<Vec<PpToken>> = Vec::new();
        let mut cur: Vec<PpToken> = Vec::new();
        let mut depth = 0usize;
        let rparen_hs;
        let mut saw_any_token = false;

        loop {
            let Some(t) = work.pop() else {
                self.diags
                    .error(call_span, "unterminated function-like macro invocation");
                return None;
            };
            if depth == 0 && t.is_punct(")") {
                rparen_hs = t.hide_set;
                if saw_any_token || !params.is_empty() || variadic {
                    raw_args.push(cur);
                }
                break;
            }
            saw_any_token = true;
            if t.is_punct("(") {
                depth += 1;
                cur.push(t);
            } else if t.is_punct(")") {
                depth = depth.saturating_sub(1);
                cur.push(t);
            } else if depth == 0 && t.is_punct(",") {
                raw_args.push(cur);
                cur = Vec::new();
            } else {
                cur.push(t);
            }
        }

        if variadic {
            if raw_args.len() < params.len() {
                // Allow omitting trailing empty variadic argument when zero named args exist
                if !(params.is_empty() && raw_args.is_empty()) {
                    self.diags.error(
                        call_span,
                        format!(
                            "too few arguments to variadic macro (expected at least {}, got {})",
                            params.len(),
                            raw_args.len()
                        ),
                    );
                    return None;
                }
            }
            let mut final_args = Vec::with_capacity(params.len() + 1);
            for idx in 0..params.len() {
                final_args.push(raw_args.get(idx).cloned().unwrap_or_default());
            }
            // Combine all variadic arguments with `,` tokens
            let mut va_tokens = Vec::new();
            for (va_idx, arg) in raw_args.iter().skip(params.len()).enumerate() {
                if va_idx > 0 {
                    va_tokens.push(PpToken::new(PpTokenKind::Punct, ",", call_span, false, false));
                }
                va_tokens.extend(arg.iter().cloned());
            }
            final_args.push(va_tokens);
            Some((final_args, rparen_hs))
        } else {
            // Special case: 0-param macro invoked as `FOO()` has `raw_args = []` (or `[[]]`)
            if params.is_empty() && raw_args.len() == 1 && raw_args[0].is_empty() {
                raw_args.clear();
            }
            if raw_args.len() != params.len() {
                self.diags.error(
                    call_span,
                    format!(
                        "macro argument count mismatch (expected {}, got {})",
                        params.len(),
                        raw_args.len()
                    ),
                );
                return None;
            }
            Some((raw_args, rparen_hs))
        }
    }

    fn substitute_function_macro(
        &mut self,
        body: &[PpToken],
        params: &[String],
        variadic: bool,
        args: &[Vec<PpToken>],
        call_span: Span,
    ) -> Vec<PpToken> {
        let lookup_arg = |name: &str| -> Option<&[PpToken]> {
            if variadic && name == "__VA_ARGS__" {
                return args.last().map(|v| v.as_slice());
            }
            params
                .iter()
                .position(|p| p == name)
                .map(|idx| args[idx].as_slice())
        };

        let mut out: Vec<PpToken> = Vec::new();
        let mut i = 0;

        while i < body.len() {
            // GNU `, ## __VA_ARGS__`: elide comma when `__VA_ARGS__` is empty!
            if variadic
                && body[i].is_punct(",")
                && body.get(i + 1).map_or(false, |t| t.is_punct("##"))
                && body.get(i + 2).map_or(false, |t| t.is_ident("__VA_ARGS__"))
            {
                let va = lookup_arg("__VA_ARGS__").unwrap_or(&[]);
                if !va.is_empty() {
                    out.push(body[i].clone());
                    let exp = self.expand_tokens(va);
                    out.extend(exp);
                }
                i += 3;
                continue;
            }

            // `# param` stringification
            if body[i].is_punct("#") {
                if let Some(next) = body.get(i + 1) {
                    if next.kind == PpTokenKind::Ident {
                        if let Some(raw_arg) = lookup_arg(&next.text) {
                            let s = stringize(raw_arg);
                            out.push(PpToken::new(
                                PpTokenKind::StringLit,
                                s,
                                body[i].span,
                                body[i].leading_space,
                                false,
                            ));
                            i += 2;
                            continue;
                        }
                    }
                }
            }

            // `lhs ## rhs` pasting
            if body.get(i + 1).map_or(false, |t| t.is_punct("##")) {
                let lhs_toks: Vec<PpToken> = if body[i].kind == PpTokenKind::Ident {
                    if let Some(raw_arg) = lookup_arg(&body[i].text) {
                        raw_arg.to_vec()
                    } else {
                        vec![body[i].clone()]
                    }
                } else {
                    vec![body[i].clone()]
                };
                out.extend(lhs_toks);
                i += 1;
                while i < body.len() && body[i].is_punct("##") {
                    i += 1; // skip `##`
                    if i >= body.len() {
                        break;
                    }
                    let rhs_toks: Vec<PpToken> = if body[i].kind == PpTokenKind::Ident {
                        if let Some(raw_arg) = lookup_arg(&body[i].text) {
                            raw_arg.to_vec()
                        } else {
                            vec![body[i].clone()]
                        }
                    } else {
                        vec![body[i].clone()]
                    };
                    i += 1;
                    self.paste_into(&mut out, &rhs_toks, call_span);
                }
                continue;
            }

            // Regular parameter substitution (macro-expanded before insertion)
            if body[i].kind == PpTokenKind::Ident {
                if let Some(raw_arg) = lookup_arg(&body[i].text) {
                    let mut exp = self.expand_tokens(raw_arg);
                    if let Some(first) = exp.first_mut() {
                        first.leading_space = body[i].leading_space;
                        first.at_bol = body[i].at_bol;
                    }
                    out.extend(exp);
                    i += 1;
                    continue;
                }
            }

            out.push(body[i].clone());
            i += 1;
        }

        out
    }

    fn apply_pasting(&mut self, body: &[PpToken], call_span: Span) -> Vec<PpToken> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < body.len() {
            if body[i].is_punct("##") {
                i += 1;
                if i < body.len() {
                    let rhs = [body[i].clone()];
                    self.paste_into(&mut out, &rhs, call_span);
                    i += 1;
                }
            } else {
                out.push(body[i].clone());
                i += 1;
            }
        }
        out
    }

    fn paste_into(&mut self, lhs: &mut Vec<PpToken>, rhs: &[PpToken], span: Span) {
        if rhs.is_empty() {
            return;
        }
        let Some(left) = lhs.pop() else {
            lhs.extend(rhs.iter().cloned());
            return;
        };
        let combined = format!("{}{}", left.text, rhs[0].text);
        let fid = self.sm.add_file("<paste>", &combined);
        let mut lexed = lex_pp(&combined, fid, self.diags);
        lexed.retain(|t| t.kind != PpTokenKind::Newline);
        if lexed.len() != 1 {
            self.diags.error(
                span,
                format!("pasting '{}' and '{}' does not produce a valid token", left.text, rhs[0].text),
            );
        }
        if let Some(mut pasted) = lexed.into_iter().next() {
            pasted.leading_space = left.leading_space;
            pasted.span = left.span;
            lhs.push(pasted);
        }
        lhs.extend(rhs[1..].iter().cloned());
    }
}

fn stringize(tokens: &[PpToken]) -> String {
    let mut raw = String::new();
    for (idx, t) in tokens.iter().enumerate() {
        if idx > 0 && t.leading_space {
            raw.push(' ');
        }
        raw.push_str(&t.text);
    }
    let mut out = String::with_capacity(raw.len() + 2);
    out.push('"');
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub fn render_tokens(tokens: &[PpToken]) -> String {
    let mut out = String::new();
    for (idx, t) in tokens.iter().enumerate() {
        if idx > 0 && (t.leading_space || t.at_bol || needs_space(&tokens[idx - 1], t)) {
            out.push(' ');
        }
        out.push_str(&t.text);
    }
    out
}

fn needs_space(prev: &PpToken, cur: &PpToken) -> bool {
    matches!(
        (prev.kind, cur.kind),
        (PpTokenKind::Ident | PpTokenKind::Number, PpTokenKind::Ident | PpTokenKind::Number)
    )
}
