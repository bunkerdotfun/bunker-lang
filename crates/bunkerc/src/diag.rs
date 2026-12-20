//! Diagnostics: an error or warning at a line and column, printed with the source line.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Span {
    pub line: u32,
    pub col: u32,
}

#[derive(Clone, Debug)]
pub struct Diag {
    pub span: Span,
    pub msg: String,
    pub help: Option<String>,
}

impl Diag {
    pub fn new(span: Span, msg: impl Into<String>) -> Self {
        Self { span, msg: msg.into(), help: None }
    }

    pub fn help(mut self, help: impl Into<String>) -> Self {
        self.help = Some(help.into());
        self
    }

    /// `file:line:col: error: msg`, the source line, a caret, and the help if any.
    pub fn render(&self, kind: &str, file: &str, src: &str) -> String {
        let mut s = format!("{file}:{}:{}: {kind}: {}\n", self.span.line, self.span.col, self.msg);
        if let Some(text) = src.lines().nth(self.span.line.saturating_sub(1) as usize) {
            let n = self.span.line.to_string();
            s += &format!("{:w$} |\n{n} | {text}\n{:w$} | {}^\n", "", "", " ".repeat(self.span.col.saturating_sub(1) as usize), w = n.len());
        }
        if let Some(h) = &self.help {
            s += &format!("  = help: {h}\n");
        }
        s
    }
}
