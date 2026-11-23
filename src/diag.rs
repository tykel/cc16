use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct FileId(pub u32);

/// Compact, Copy-able source span with optional macro-expansion provenance.
/// `exp == 0` means no expansion parent; otherwise `exp - 1` indexes `SourceMap::expansions`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Span {
    pub file: FileId,
    pub start: u32,
    pub end: u32,
    pub exp: u32,
}

impl Span {
    pub const DUMMY: Span = Span {
        file: FileId(0),
        start: 0,
        end: 0,
        exp: 0,
    };

    pub fn new(file: FileId, start: u32, end: u32) -> Self {
        Self {
            file,
            start,
            end: end.max(start),
            exp: 0,
        }
    }

    pub fn with_expansion(mut self, exp: u32) -> Self {
        self.exp = exp;
        self
    }

    pub fn merge(self, other: Span) -> Span {
        if self.file == other.file && self.exp == other.exp {
            Span {
                file: self.file,
                start: self.start.min(other.start),
                end: self.end.max(other.end),
                exp: self.exp,
            }
        } else {
            self
        }
    }
}

#[derive(Debug, Clone)]
pub struct SourceFile {
    pub name: String,
    pub content: String,
    line_starts: Vec<u32>,
}

impl SourceFile {
    pub fn new(name: impl Into<String>, content: impl Into<String>) -> Self {
        let content = content.into();
        let mut line_starts = vec![0u32];
        for (i, b) in content.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push((i + 1) as u32);
            }
        }
        Self {
            name: name.into(),
            content,
            line_starts,
        }
    }

    /// Returns 1-based `(line, col)` for a byte offset.
    pub fn line_col(&self, offset: u32) -> (usize, usize) {
        let off = offset.min(self.content.len() as u32);
        let idx = match self.line_starts.binary_search(&off) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        };
        let line_start = self.line_starts[idx];
        (idx + 1, (off - line_start) as usize + 1)
    }

    /// Returns the text of a 1-based line without trailing `\r` or `\n`.
    pub fn line_text(&self, line: usize) -> &str {
        if line == 0 || line > self.line_starts.len() {
            return "";
        }
        let start = self.line_starts[line - 1] as usize;
        let end = if line < self.line_starts.len() {
            self.line_starts[line] as usize
        } else {
            self.content.len()
        };
        self.content[start..end].trim_end_matches(['\r', '\n'])
    }
}

#[derive(Debug, Default)]
pub struct SourceMap {
    files: Vec<SourceFile>,
    expansions: Vec<Span>,
}

impl SourceMap {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_file(&mut self, name: impl Into<String>, content: impl Into<String>) -> FileId {
        let id = FileId(self.files.len() as u32);
        self.files.push(SourceFile::new(name, content));
        id
    }

    pub fn file(&self, id: FileId) -> Option<&SourceFile> {
        self.files.get(id.0 as usize)
    }

    pub fn add_expansion(&mut self, call_site: Span) -> u32 {
        self.expansions.push(call_site);
        self.expansions.len() as u32
    }

    pub fn expansion_parent(&self, exp: u32) -> Option<Span> {
        if exp == 0 {
            None
        } else {
            self.expansions.get((exp - 1) as usize).copied()
        }
    }

    pub fn render(&self, diag: &Diagnostic) -> String {
        let mut out = String::new();
        self.render_entry(&mut out, diag.severity, diag.span, &diag.message);
        for note in &diag.notes {
            self.render_entry(&mut out, Severity::Note, note.span, &note.message);
        }
        let mut cur_exp = diag.span.exp;
        let mut depth = 0;
        while let Some(call_site) = self.expansion_parent(cur_exp) {
            if depth >= 32 {
                break;
            }
            self.render_entry(&mut out, Severity::Note, call_site, "in expansion of macro");
            cur_exp = call_site.exp;
            depth += 1;
        }
        out
    }

    fn render_entry(&self, out: &mut String, sev: Severity, span: Span, msg: &str) {
        if let Some(file) = self.file(span.file) {
            let (line, col) = file.line_col(span.start);
            out.push_str(&format!(
                "{}:{}:{}: {}: {}\n",
                file.name, line, col, sev, msg
            ));
            let text = file.line_text(line);
            let line_num = line.to_string();
            let pad = " ".repeat(line_num.len());
            out.push_str(&format!(" {} |\n", pad));
            out.push_str(&format!(" {} | {}\n", line_num, text));
            let caret_len = if span.end > span.start {
                let (end_line, end_col) = file.line_col(span.end);
                if end_line == line && end_col > col {
                    end_col - col
                } else {
                    1
                }
            } else {
                1
            };
            let prefix_spaces: String = text
                .chars()
                .take(col.saturating_sub(1))
                .map(|c| if c == '\t' { '\t' } else { ' ' })
                .collect();
            out.push_str(&format!(
                " {} | {}{}\n",
                pad,
                prefix_spaces,
                "^".repeat(caret_len.max(1))
            ));
        } else {
            out.push_str(&format!("{}: {}\n", sev, msg));
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
    Note,
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Severity::Error => write!(f, "error"),
            Severity::Warning => write!(f, "warning"),
            Severity::Note => write!(f, "note"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Note {
    pub span: Span,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct Diagnostic {
    pub severity: Severity,
    pub span: Span,
    pub message: String,
    pub notes: Vec<Note>,
}

impl Diagnostic {
    pub fn error(span: Span, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Error,
            span,
            message: message.into(),
            notes: Vec::new(),
        }
    }

    pub fn warning(span: Span, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Warning,
            span,
            message: message.into(),
            notes: Vec::new(),
        }
    }

    pub fn with_note(mut self, span: Span, message: impl Into<String>) -> Self {
        self.notes.push(Note {
            span,
            message: message.into(),
        });
        self
    }
}

#[derive(Debug, Default)]
pub struct DiagBag {
    diags: Vec<Diagnostic>,
}

impl DiagBag {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn emit(&mut self, diag: Diagnostic) {
        self.diags.push(diag);
    }

    pub fn error(&mut self, span: Span, msg: impl Into<String>) {
        self.diags.push(Diagnostic::error(span, msg));
    }

    pub fn warning(&mut self, span: Span, msg: impl Into<String>) {
        self.diags.push(Diagnostic::warning(span, msg));
    }

    pub fn has_errors(&self) -> bool {
        self.diags.iter().any(|d| d.severity == Severity::Error)
    }

    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diags
    }

    pub fn render_all(&self, sm: &SourceMap) -> String {
        let mut out = String::new();
        for d in &self.diags {
            out.push_str(&sm.render(d));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_col_and_render() {
        let mut sm = SourceMap::new();
        let fid = sm.add_file("test.c", "int main(void) {\n    long x = 1;\n}\n");
        let start = "int main(void) {\n    ".len() as u32;
        let span = Span::new(fid, start, start + 4);
        let file = sm.file(fid).unwrap();
        assert_eq!(file.line_col(start), (2, 5));

        let diag = Diagnostic::error(span, "'long' is not supported in v1")
            .with_note(Span::new(fid, 0, 3), "in function 'main'");
        let rendered = sm.render(&diag);
        assert!(rendered.contains("test.c:2:5: error: 'long' is not supported in v1"));
        assert!(rendered.contains("    ^^^^"));
        assert!(rendered.contains("test.c:1:1: note: in function 'main'"));
    }

    #[test]
    fn macro_expansion_backtrace() {
        let mut sm = SourceMap::new();
        let fid = sm.add_file("macro.c", "#define BAD long\nBAD x;\n");
        let call_site = Span::new(fid, 17, 20);
        let exp = sm.add_expansion(call_site);
        let def_span = Span::new(fid, 12, 16).with_expansion(exp);
        let rendered = sm.render(&Diagnostic::error(def_span, "bad type"));
        assert!(rendered.contains("macro.c:1:13: error: bad type"));
        assert!(rendered.contains("macro.c:2:1: note: in expansion of macro"));
    }
}
