use eframe::egui::text::LayoutJob;
use eframe::egui::{Color32, FontId, TextFormat};

use crate::features::changes::diff_view::SearchHighlight;
use crate::features::search::engine::find_match_ranges;
use crate::theme::ThemePalette;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyntaxLang {
    Rust,
    JavaScript,
    Python,
    Go,
    CStyle,
    Json,
    Markup,
    Css,
    Config,
    Shell,
    Sql,
    Markdown,
    Plain,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyntaxTokenKind {
    Normal,
    Keyword,
    String,
    Comment,
    Number,
    Type,
    Function,
    Operator,
}

impl SyntaxTokenKind {
    pub fn color(self, pal: &ThemePalette) -> Color32 {
        match self {
            SyntaxTokenKind::Normal => pal.diff_ctx_fg,
            SyntaxTokenKind::Keyword => pal.syntax_keyword,
            SyntaxTokenKind::String => pal.syntax_string,
            SyntaxTokenKind::Comment => pal.syntax_comment,
            SyntaxTokenKind::Number => pal.syntax_number,
            SyntaxTokenKind::Type => pal.syntax_type,
            SyntaxTokenKind::Function => pal.syntax_function,
            SyntaxTokenKind::Operator => pal.syntax_operator,
        }
    }
}

pub fn detect_language(rel_path: &str) -> SyntaxLang {
    let normalized = rel_path.trim().replace('\\', "/");
    let file_name = normalized
        .rsplit('/')
        .next()
        .unwrap_or(normalized.as_str())
        .to_ascii_lowercase();

    match file_name.as_str() {
        "dockerfile" | "makefile" | "gnumakefile" | "justfile" | ".bashrc" | ".zshrc" => {
            return SyntaxLang::Shell;
        }
        "cargo.lock" | "go.mod" | "go.sum" | ".gitignore" | ".gitattributes" | ".editorconfig" => {
            return SyntaxLang::Config;
        }
        _ => {}
    }
    if file_name.starts_with(".env") {
        return SyntaxLang::Config;
    }

    let ext = file_name.rsplit_once('.').map(|(_, e)| e).unwrap_or("");

    match ext {
        "rs" => SyntaxLang::Rust,
        "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "mts" | "cts" => SyntaxLang::JavaScript,
        "py" | "pyi" | "pyw" => SyntaxLang::Python,
        "go" => SyntaxLang::Go,
        "c" | "h" | "cpp" | "cc" | "cxx" | "hpp" | "hh" | "hxx" | "java" | "kt" | "kts" | "cs"
        | "swift" | "dart" | "php" | "scala" | "m" | "mm" => SyntaxLang::CStyle,
        "json" | "jsonc" | "json5" | "arb" => SyntaxLang::Json,
        "html" | "htm" | "xml" | "svg" | "vue" | "svelte" | "xhtml" | "csproj" | "plist" => {
            SyntaxLang::Markup
        }
        "css" | "scss" | "sass" | "less" => SyntaxLang::Css,
        "toml" | "yaml" | "yml" | "ini" | "env" | "cfg" | "conf" | "properties" | "lock" => {
            SyntaxLang::Config
        }
        "sh" | "bash" | "zsh" | "fish" | "ps1" | "psm1" | "psd1" | "bat" | "cmd" => {
            SyntaxLang::Shell
        }
        "sql" => SyntaxLang::Sql,
        "md" | "markdown" | "mdx" => SyntaxLang::Markdown,
        _ => SyntaxLang::Plain,
    }
}

fn push_span(
    spans: &mut Vec<(usize, usize, SyntaxTokenKind)>,
    start: usize,
    end: usize,
    kind: SyntaxTokenKind,
) {
    if start >= end {
        return;
    }
    if let Some(last) = spans.last_mut()
        && last.1 == start
        && last.2 == kind
    {
        last.1 = end;
        return;
    }
    spans.push((start, end, kind));
}

#[inline]
fn is_ident_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '_'
}

#[inline]
fn is_ident_cont(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

fn is_keyword(word: &str, lang: SyntaxLang) -> bool {
    match lang {
        SyntaxLang::Rust => matches!(
            word,
            "as" | "async"
                | "await"
                | "break"
                | "const"
                | "continue"
                | "crate"
                | "dyn"
                | "else"
                | "enum"
                | "extern"
                | "false"
                | "fn"
                | "for"
                | "if"
                | "impl"
                | "in"
                | "let"
                | "loop"
                | "match"
                | "mod"
                | "move"
                | "mut"
                | "pub"
                | "ref"
                | "return"
                | "self"
                | "Self"
                | "static"
                | "struct"
                | "super"
                | "trait"
                | "true"
                | "type"
                | "unsafe"
                | "use"
                | "where"
                | "while"
        ),
        SyntaxLang::JavaScript => matches!(
            word,
            "as" | "async"
                | "await"
                | "break"
                | "case"
                | "catch"
                | "class"
                | "const"
                | "continue"
                | "debugger"
                | "default"
                | "delete"
                | "do"
                | "else"
                | "enum"
                | "export"
                | "extends"
                | "false"
                | "finally"
                | "for"
                | "from"
                | "function"
                | "get"
                | "if"
                | "implements"
                | "import"
                | "in"
                | "instanceof"
                | "interface"
                | "let"
                | "new"
                | "null"
                | "of"
                | "package"
                | "private"
                | "protected"
                | "public"
                | "readonly"
                | "return"
                | "set"
                | "static"
                | "super"
                | "switch"
                | "this"
                | "throw"
                | "true"
                | "try"
                | "type"
                | "typeof"
                | "undefined"
                | "var"
                | "void"
                | "while"
                | "with"
                | "yield"
        ),
        SyntaxLang::Python => matches!(
            word,
            "False"
                | "None"
                | "True"
                | "and"
                | "as"
                | "assert"
                | "async"
                | "await"
                | "break"
                | "class"
                | "continue"
                | "def"
                | "del"
                | "elif"
                | "else"
                | "except"
                | "finally"
                | "for"
                | "from"
                | "global"
                | "if"
                | "import"
                | "in"
                | "is"
                | "lambda"
                | "match"
                | "case"
                | "nonlocal"
                | "not"
                | "or"
                | "pass"
                | "raise"
                | "return"
                | "self"
                | "try"
                | "while"
                | "with"
                | "yield"
        ),
        SyntaxLang::Go => matches!(
            word,
            "break"
                | "case"
                | "chan"
                | "const"
                | "continue"
                | "default"
                | "defer"
                | "else"
                | "fallthrough"
                | "false"
                | "for"
                | "func"
                | "go"
                | "goto"
                | "if"
                | "import"
                | "interface"
                | "map"
                | "nil"
                | "package"
                | "range"
                | "return"
                | "select"
                | "struct"
                | "switch"
                | "true"
                | "type"
                | "var"
        ),
        SyntaxLang::CStyle => matches!(
            word,
            "abstract"
                | "async"
                | "await"
                | "bool"
                | "break"
                | "case"
                | "catch"
                | "class"
                | "const"
                | "continue"
                | "default"
                | "delete"
                | "do"
                | "echo"
                | "else"
                | "enum"
                | "extends"
                | "false"
                | "final"
                | "finally"
                | "fn"
                | "for"
                | "foreach"
                | "fun"
                | "function"
                | "if"
                | "implements"
                | "import"
                | "in"
                | "include"
                | "inline"
                | "interface"
                | "internal"
                | "let"
                | "namespace"
                | "new"
                | "null"
                | "nullptr"
                | "override"
                | "package"
                | "private"
                | "protected"
                | "public"
                | "readonly"
                | "return"
                | "sealed"
                | "sizeof"
                | "static"
                | "struct"
                | "super"
                | "switch"
                | "template"
                | "this"
                | "throw"
                | "throws"
                | "true"
                | "try"
                | "typedef"
                | "typename"
                | "using"
                | "val"
                | "var"
                | "virtual"
                | "void"
                | "while"
        ),
        SyntaxLang::Json => matches!(word, "true" | "false" | "null"),
        SyntaxLang::Config => matches!(
            word,
            "true" | "false" | "null" | "yes" | "no" | "on" | "off"
        ),
        SyntaxLang::Shell => matches!(
            word,
            "if" | "then"
                | "else"
                | "elif"
                | "fi"
                | "for"
                | "in"
                | "do"
                | "done"
                | "while"
                | "until"
                | "case"
                | "esac"
                | "function"
                | "return"
                | "local"
                | "export"
                | "readonly"
                | "param"
                | "foreach"
                | "switch"
                | "try"
                | "catch"
                | "finally"
                | "true"
                | "false"
                | "null"
        ),
        SyntaxLang::Sql => matches!(
            word.to_ascii_lowercase().as_str(),
            "select"
                | "from"
                | "where"
                | "insert"
                | "into"
                | "values"
                | "update"
                | "set"
                | "delete"
                | "create"
                | "table"
                | "alter"
                | "drop"
                | "index"
                | "join"
                | "inner"
                | "left"
                | "right"
                | "outer"
                | "on"
                | "as"
                | "and"
                | "or"
                | "not"
                | "null"
                | "is"
                | "in"
                | "order"
                | "by"
                | "group"
                | "having"
                | "limit"
                | "offset"
                | "union"
                | "distinct"
                | "primary"
                | "key"
                | "foreign"
                | "references"
                | "default"
                | "true"
                | "false"
                | "begin"
                | "commit"
                | "rollback"
        ),
        SyntaxLang::Css => matches!(
            word,
            "important"
                | "from"
                | "to"
                | "and"
                | "or"
                | "not"
                | "only"
                | "screen"
                | "none"
                | "auto"
                | "inherit"
                | "initial"
                | "unset"
        ),
        SyntaxLang::Markup | SyntaxLang::Markdown | SyntaxLang::Plain => false,
    }
}

fn is_builtin_type(word: &str, lang: SyntaxLang) -> bool {
    match lang {
        SyntaxLang::Rust => matches!(
            word,
            "bool"
                | "char"
                | "str"
                | "usize"
                | "isize"
                | "u8"
                | "u16"
                | "u32"
                | "u64"
                | "u128"
                | "i8"
                | "i16"
                | "i32"
                | "i64"
                | "i128"
                | "f32"
                | "f64"
                | "String"
                | "Vec"
                | "Option"
                | "Result"
                | "Box"
                | "Arc"
                | "Rc"
                | "HashMap"
                | "HashSet"
                | "Path"
                | "PathBuf"
        ),
        SyntaxLang::JavaScript => matches!(
            word,
            "string"
                | "number"
                | "boolean"
                | "any"
                | "unknown"
                | "never"
                | "object"
                | "symbol"
                | "bigint"
                | "Promise"
                | "Array"
                | "Record"
                | "Partial"
                | "Map"
                | "Set"
                | "Error"
                | "Date"
        ),
        SyntaxLang::Python => matches!(
            word,
            "int"
                | "float"
                | "str"
                | "bool"
                | "bytes"
                | "list"
                | "dict"
                | "set"
                | "tuple"
                | "object"
                | "Any"
                | "Optional"
                | "Union"
                | "List"
                | "Dict"
                | "Set"
                | "Tuple"
        ),
        SyntaxLang::Go => matches!(
            word,
            "bool"
                | "byte"
                | "complex64"
                | "complex128"
                | "error"
                | "float32"
                | "float64"
                | "int"
                | "int8"
                | "int16"
                | "int32"
                | "int64"
                | "rune"
                | "string"
                | "uint"
                | "uint8"
                | "uint16"
                | "uint32"
                | "uint64"
                | "uintptr"
                | "any"
        ),
        SyntaxLang::CStyle => matches!(
            word,
            "int"
                | "long"
                | "short"
                | "char"
                | "float"
                | "double"
                | "bool"
                | "boolean"
                | "byte"
                | "uint"
                | "size_t"
                | "int8_t"
                | "uint8_t"
                | "int16_t"
                | "uint16_t"
                | "int32_t"
                | "uint32_t"
                | "int64_t"
                | "uint64_t"
                | "string"
                | "String"
                | "List"
                | "Map"
                | "Set"
                | "Object"
                | "Dynamic"
        ),
        SyntaxLang::Sql => matches!(
            word.to_ascii_lowercase().as_str(),
            "integer"
                | "int"
                | "bigint"
                | "smallint"
                | "text"
                | "varchar"
                | "char"
                | "boolean"
                | "real"
                | "numeric"
                | "decimal"
                | "blob"
                | "date"
                | "timestamp"
                | "json"
                | "jsonb"
                | "uuid"
        ),
        _ => false,
    }
}

fn looks_like_pascal_type(word: &str) -> bool {
    let mut chars = word.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_uppercase() {
        return false;
    }
    chars.any(|c| c.is_ascii_lowercase())
}

fn scan_quoted(bytes: &[u8], start: usize, quote: u8) -> usize {
    let mut i = start + 1;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' {
            if i + 1 < bytes.len() {
                // Advance past backslash and the first UTF-8 char or byte safely.
                i += 1;
                while i < bytes.len() && (bytes[i] & 0b1100_0000) == 0b1000_0000 {
                    i += 1;
                }
                if i < bytes.len() && bytes[i] < 0x80 {
                    i += 1;
                } else if i < bytes.len() {
                    i += 1;
                    while i < bytes.len() && (bytes[i] & 0b1100_0000) == 0b1000_0000 {
                        i += 1;
                    }
                }
            } else {
                i += 1;
            }
            continue;
        }
        if b == quote {
            return i + 1;
        }
        i += 1;
    }
    bytes.len()
}

fn is_single_line_comment_at(bytes: &[u8], i: usize, lang: SyntaxLang) -> bool {
    let rem = &bytes[i..];
    match lang {
        SyntaxLang::Rust
        | SyntaxLang::JavaScript
        | SyntaxLang::Go
        | SyntaxLang::CStyle
        | SyntaxLang::Json
        | SyntaxLang::Css => rem.starts_with(b"//"),
        SyntaxLang::Python | SyntaxLang::Config | SyntaxLang::Shell => {
            if rem.starts_with(b"#") {
                // Avoid treating CSS-like hex colors inside quotes, already handled before comment check.
                true
            } else {
                false
            }
        }
        SyntaxLang::Sql => rem.starts_with(b"--"),
        SyntaxLang::Markup | SyntaxLang::Markdown | SyntaxLang::Plain => false,
    }
}

fn is_number_start(bytes: &[u8], i: usize) -> bool {
    if bytes[i].is_ascii_digit() {
        return true;
    }
    bytes[i] == b'.' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit)
}

fn scan_number(bytes: &[u8], start: usize) -> usize {
    let mut i = start;
    if bytes[i..].starts_with(b"0x") || bytes[i..].starts_with(b"0X") {
        i += 2;
        while i < bytes.len() && (bytes[i].is_ascii_hexdigit() || bytes[i] == b'_') {
            i += 1;
        }
        return i;
    }
    if bytes[i..].starts_with(b"0b") || bytes[i..].starts_with(b"0B") {
        i += 2;
        while i < bytes.len() && (matches!(bytes[i], b'0' | b'1' | b'_')) {
            i += 1;
        }
        return i;
    }
    while i < bytes.len()
        && (bytes[i].is_ascii_digit()
            || matches!(bytes[i], b'.' | b'_' | b'e' | b'E')
            || (matches!(bytes[i], b'+' | b'-')
                && i > start
                && matches!(bytes[i - 1], b'e' | b'E')))
    {
        i += 1;
    }
    // Common CSS/Rust suffixes (px, rem, em, f32, u64, i32, usize, %)
    if i < bytes.len() && bytes[i] == b'%' {
        return i + 1;
    }
    while i < bytes.len() && bytes[i].is_ascii_alphanumeric() {
        i += 1;
    }
    i
}

pub fn tokenize_line(line: &str, lang: SyntaxLang) -> Vec<(usize, usize, SyntaxTokenKind)> {
    let len = line.len();
    if len == 0 {
        return Vec::new();
    }
    if lang == SyntaxLang::Plain {
        return vec![(0, len, SyntaxTokenKind::Normal)];
    }

    let bytes = line.as_bytes();
    let mut spans = Vec::with_capacity(16);

    if lang == SyntaxLang::Markdown {
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        if trimmed.starts_with('#') {
            push_span(&mut spans, 0, indent, SyntaxTokenKind::Normal);
            push_span(&mut spans, indent, len, SyntaxTokenKind::Keyword);
            return spans;
        }
        if trimmed.starts_with("```") {
            push_span(&mut spans, 0, len, SyntaxTokenKind::Comment);
            return spans;
        }
        if trimmed.starts_with('>') {
            push_span(&mut spans, 0, indent, SyntaxTokenKind::Normal);
            push_span(&mut spans, indent, len, SyntaxTokenKind::Comment);
            return spans;
        }
    }

    if lang == SyntaxLang::Config {
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            push_span(&mut spans, 0, indent, SyntaxTokenKind::Normal);
            push_span(&mut spans, indent, len, SyntaxTokenKind::Type);
            return spans;
        }
    }

    let mut i = 0usize;
    let mut after_lt = false;

    while i < len {
        let b = bytes[i];

        // Comments
        if lang == SyntaxLang::Markup && bytes[i..].starts_with(b"<!--") {
            let end = line[i + 4..].find("-->").map_or(len, |rel| i + 4 + rel + 3);
            push_span(&mut spans, i, end, SyntaxTokenKind::Comment);
            i = end;
            after_lt = false;
            continue;
        }
        if matches!(
            lang,
            SyntaxLang::Rust
                | SyntaxLang::JavaScript
                | SyntaxLang::Go
                | SyntaxLang::CStyle
                | SyntaxLang::Css
                | SyntaxLang::Sql
        ) && bytes[i..].starts_with(b"/*")
        {
            let end = line[i + 2..].find("*/").map_or(len, |rel| i + 2 + rel + 2);
            push_span(&mut spans, i, end, SyntaxTokenKind::Comment);
            i = end;
            after_lt = false;
            continue;
        }
        if is_single_line_comment_at(bytes, i, lang) {
            // Rust attributes #[...] or #![...] are not comments, handled below.
            push_span(&mut spans, i, len, SyntaxTokenKind::Comment);
            break;
        }

        // Rust attribute or C preprocessor (#[...], #![...], #include)
        if b == b'#' {
            if lang == SyntaxLang::Rust
                && (bytes[i..].starts_with(b"#[") || bytes[i..].starts_with(b"#!["))
            {
                let end = line[i..].find(']').map_or(len, |rel| i + rel + 1);
                push_span(&mut spans, i, end, SyntaxTokenKind::Type);
                i = end;
                after_lt = false;
                continue;
            }
            if lang == SyntaxLang::CStyle {
                push_span(&mut spans, i, i + 1, SyntaxTokenKind::Keyword);
                i += 1;
                while i < len && bytes[i].is_ascii_alphanumeric() {
                    let s = i;
                    while i < len && bytes[i].is_ascii_alphanumeric() {
                        i += 1;
                    }
                    push_span(&mut spans, s, i, SyntaxTokenKind::Keyword);
                }
                after_lt = false;
                continue;
            }
            if lang == SyntaxLang::Css {
                let mut end = i + 1;
                while end < len && bytes[end].is_ascii_hexdigit() {
                    end += 1;
                }
                if matches!(end - (i + 1), 3 | 4 | 6 | 8) {
                    push_span(&mut spans, i, end, SyntaxTokenKind::Number);
                    i = end;
                    after_lt = false;
                    continue;
                }
            }
        }

        // Quoted strings
        if b == b'"' {
            let end = scan_quoted(bytes, i, b'"');
            let kind = if lang == SyntaxLang::Json {
                let mut j = end;
                while j < len && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < len && bytes[j] == b':' {
                    SyntaxTokenKind::Type
                } else {
                    SyntaxTokenKind::String
                }
            } else {
                SyntaxTokenKind::String
            };
            push_span(&mut spans, i, end, kind);
            i = end;
            after_lt = false;
            continue;
        }
        if b == b'\'' {
            if lang == SyntaxLang::Rust {
                // Distinguish Rust lifetime ('a, 'static) vs char literal ('x', '\n')
                let next_is_ident = bytes.get(i + 1).is_some_and(|&c| is_ident_start(c as char));
                let is_char_lit = bytes.get(i + 1) == Some(&b'\\')
                    || bytes.get(i + 2) == Some(&b'\'')
                    || line[i + 1..].find('\'').is_some_and(|pos| {
                        pos > 0 && !line[i + 1..i + 1 + pos].chars().any(|c| c.is_whitespace())
                    });
                if next_is_ident && !is_char_lit {
                    let mut end = i + 1;
                    while end < len && is_ident_cont(bytes[end] as char) {
                        end += 1;
                    }
                    push_span(&mut spans, i, end, SyntaxTokenKind::Type);
                    i = end;
                    after_lt = false;
                    continue;
                }
            }
            if lang != SyntaxLang::Markdown {
                let end = scan_quoted(bytes, i, b'\'');
                push_span(&mut spans, i, end, SyntaxTokenKind::String);
                i = end;
                after_lt = false;
                continue;
            }
        }
        if b == b'`'
            && matches!(
                lang,
                SyntaxLang::JavaScript
                    | SyntaxLang::Go
                    | SyntaxLang::Markdown
                    | SyntaxLang::Shell
                    | SyntaxLang::Sql
            )
        {
            let end = scan_quoted(bytes, i, b'`');
            push_span(&mut spans, i, end, SyntaxTokenKind::String);
            i = end;
            after_lt = false;
            continue;
        }

        // Markup delimiters
        if lang == SyntaxLang::Markup {
            if bytes[i..].starts_with(b"</") {
                push_span(&mut spans, i, i + 2, SyntaxTokenKind::Operator);
                i += 2;
                after_lt = true;
                continue;
            }
            if b == b'<' {
                push_span(&mut spans, i, i + 1, SyntaxTokenKind::Operator);
                i += 1;
                after_lt = true;
                continue;
            }
            if bytes[i..].starts_with(b"/>") {
                push_span(&mut spans, i, i + 2, SyntaxTokenKind::Operator);
                i += 2;
                after_lt = false;
                continue;
            }
            if b == b'>' {
                push_span(&mut spans, i, i + 1, SyntaxTokenKind::Operator);
                i += 1;
                after_lt = false;
                continue;
            }
        }

        // Decorators / CSS at-rules
        if b == b'@'
            && matches!(
                lang,
                SyntaxLang::Python | SyntaxLang::JavaScript | SyntaxLang::CStyle | SyntaxLang::Css
            )
        {
            let mut end = i + 1;
            while end < len && (is_ident_cont(bytes[end] as char) || bytes[end] == b'-') {
                end += 1;
            }
            let kind = if end > i + 1 {
                SyntaxTokenKind::Function
            } else {
                SyntaxTokenKind::Operator
            };
            push_span(&mut spans, i, end, kind);
            i = end;
            after_lt = false;
            continue;
        }

        // Numbers
        if is_number_start(bytes, i) && (i == 0 || !is_ident_cont(bytes[i - 1] as char)) {
            let end = scan_number(bytes, i);
            push_span(&mut spans, i, end, SyntaxTokenKind::Number);
            i = end;
            after_lt = false;
            continue;
        }

        // Identifiers & keywords
        if b.is_ascii() && is_ident_start(b as char) {
            let start = i;
            i += 1;
            while i < len && bytes[i].is_ascii() && is_ident_cont(bytes[i] as char) {
                i += 1;
            }
            let word = &line[start..i];

            let mut look = i;
            while look < len && bytes[look].is_ascii_whitespace() {
                look += 1;
            }
            let next_byte = bytes.get(look).copied();

            let kind = if lang == SyntaxLang::Markup {
                if after_lt {
                    after_lt = false;
                    SyntaxTokenKind::Keyword
                } else if next_byte == Some(b'=') {
                    SyntaxTokenKind::Type
                } else {
                    SyntaxTokenKind::Normal
                }
            } else if lang == SyntaxLang::Config
                && spans.iter().all(|(_, _, k)| *k == SyntaxTokenKind::Normal)
                && matches!(next_byte, Some(b'=') | Some(b':'))
                && !is_keyword(word, lang)
            {
                SyntaxTokenKind::Type
            } else if is_keyword(word, lang) {
                SyntaxTokenKind::Keyword
            } else if matches!(next_byte, Some(b'('))
                || (lang == SyntaxLang::Rust && bytes.get(i) == Some(&b'!'))
            {
                SyntaxTokenKind::Function
            } else if is_builtin_type(word, lang) || looks_like_pascal_type(word) {
                SyntaxTokenKind::Type
            } else {
                SyntaxTokenKind::Normal
            };

            push_span(&mut spans, start, i, kind);
            continue;
        }

        // Whitespace vs Operators / Punctuation
        if b.is_ascii_whitespace() {
            let start = i;
            while i < len && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            push_span(&mut spans, start, i, SyntaxTokenKind::Normal);
            continue;
        }

        if b.is_ascii_punctuation() {
            push_span(&mut spans, i, i + 1, SyntaxTokenKind::Operator);
            i += 1;
            after_lt = false;
            continue;
        }

        // Non-ASCII UTF-8 characters (safe step by full char width)
        let ch_len = line[i..].chars().next().map_or(1, char::len_utf8);
        push_span(&mut spans, i, i + ch_len, SyntaxTokenKind::Normal);
        i += ch_len;
        after_lt = false;
    }

    spans
}

fn push_fmt_segment(job: &mut LayoutJob, text: &str, font: &FontId, fg: Color32, bg: Color32) {
    if text.is_empty() {
        return;
    }
    job.append(
        text,
        0.0,
        TextFormat {
            font_id: font.clone(),
            color: fg,
            background: bg,
            ..Default::default()
        },
    );
}

pub fn append_syntax_highlighted_line(
    job: &mut LayoutJob,
    line: &str,
    lang: SyntaxLang,
    font: &FontId,
    hl: SearchHighlight<'_>,
    pal: &ThemePalette,
) {
    if line.is_empty() {
        return;
    }
    let tokens = tokenize_line(line, lang);
    let matches = find_match_ranges(line, hl.query, hl.case_sensitive, hl.whole_word);

    if matches.is_empty() {
        for (start, end, kind) in tokens {
            push_fmt_segment(
                job,
                &line[start..end],
                font,
                kind.color(pal),
                Color32::TRANSPARENT,
            );
        }
        return;
    }

    let mut m_idx = 0usize;
    for (tok_start, tok_end, kind) in tokens {
        let mut cursor = tok_start;
        while cursor < tok_end {
            while m_idx < matches.len() && matches[m_idx].1 <= cursor {
                m_idx += 1;
            }
            let Some(&(ms, me)) = matches.get(m_idx) else {
                push_fmt_segment(
                    job,
                    &line[cursor..tok_end],
                    font,
                    kind.color(pal),
                    Color32::TRANSPARENT,
                );
                break;
            };
            if ms >= tok_end {
                push_fmt_segment(
                    job,
                    &line[cursor..tok_end],
                    font,
                    kind.color(pal),
                    Color32::TRANSPARENT,
                );
                break;
            }
            if cursor < ms {
                push_fmt_segment(
                    job,
                    &line[cursor..ms],
                    font,
                    kind.color(pal),
                    Color32::TRANSPARENT,
                );
                cursor = ms;
            }
            let hl_end = me.min(tok_end);
            push_fmt_segment(
                job,
                &line[cursor..hl_end],
                font,
                pal.search_match_fg,
                pal.search_match_bg,
            );
            cursor = hl_end;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_language_maps_common_extensions() {
        assert_eq!(detect_language("src/main.rs"), SyntaxLang::Rust);
        assert_eq!(
            detect_language("web/app.component.tsx"),
            SyntaxLang::JavaScript
        );
        assert_eq!(detect_language("scripts/deploy.py"), SyntaxLang::Python);
        assert_eq!(detect_language("package.json"), SyntaxLang::Json);
        assert_eq!(detect_language("Cargo.toml"), SyntaxLang::Config);
        assert_eq!(detect_language("styles/main.scss"), SyntaxLang::Css);
        assert_eq!(detect_language("templates/index.html"), SyntaxLang::Markup);
        assert_eq!(detect_language("Dockerfile"), SyntaxLang::Shell);
        assert_eq!(detect_language("README.md"), SyntaxLang::Markdown);
        assert_eq!(detect_language("notes.unknown"), SyntaxLang::Plain);
    }

    #[test]
    fn tokenize_rust_line_identifies_keywords_types_functions_strings_numbers_and_comments() {
        let line = r#"pub fn count_items(name: String) -> usize { println!("hi", 42); // ok }"#;
        let spans = tokenize_line(line, SyntaxLang::Rust);
        let texts: Vec<(&str, SyntaxTokenKind)> =
            spans.iter().map(|&(s, e, k)| (&line[s..e], k)).collect();

        assert!(texts.contains(&("pub", SyntaxTokenKind::Keyword)));
        assert!(texts.contains(&("fn", SyntaxTokenKind::Keyword)));
        assert!(texts.contains(&("count_items", SyntaxTokenKind::Function)));
        assert!(texts.contains(&("String", SyntaxTokenKind::Type)));
        assert!(texts.contains(&("usize", SyntaxTokenKind::Type)));
        assert!(texts.contains(&("println", SyntaxTokenKind::Function)));
        assert!(texts.contains(&("\"hi\"", SyntaxTokenKind::String)));
        assert!(texts.contains(&("42", SyntaxTokenKind::Number)));
        assert!(texts.contains(&("// ok }", SyntaxTokenKind::Comment)));
    }

    #[test]
    fn tokenize_json_distinguishes_keys_strings_numbers_and_booleans() {
        let line = r#"  "timeout_ms": 1500, "name": "demo", "enabled": true"#;
        let spans = tokenize_line(line, SyntaxLang::Json);
        let texts: Vec<(&str, SyntaxTokenKind)> =
            spans.iter().map(|&(s, e, k)| (&line[s..e], k)).collect();

        assert!(texts.contains(&("\"timeout_ms\"", SyntaxTokenKind::Type)));
        assert!(texts.contains(&("1500", SyntaxTokenKind::Number)));
        assert!(texts.contains(&("\"name\"", SyntaxTokenKind::Type)));
        assert!(texts.contains(&("\"demo\"", SyntaxTokenKind::String)));
        assert!(texts.contains(&("\"enabled\"", SyntaxTokenKind::Type)));
        assert!(texts.contains(&("true", SyntaxTokenKind::Keyword)));
    }

    #[test]
    fn tokenize_utf8_lines_cover_full_range_without_gaps() {
        let cases = [
            (
                SyntaxLang::Rust,
                "let árbol = \"café \\\"añejo\\\"\"; // nota rápida",
            ),
            (
                SyntaxLang::JavaScript,
                "const función = `hola ${nombre}`; // 123",
            ),
            (
                SyntaxLang::Python,
                "def saludar(título: str = 'España'): # comentario",
            ),
            (
                SyntaxLang::Markup,
                "<div class=\"título\"><!-- comentario --></div>",
            ),
            (
                SyntaxLang::Json,
                "{\"descripción\": \"acción\", \"count\": 3}",
            ),
        ];
        for (lang, line) in cases {
            let spans = tokenize_line(line, lang);
            assert!(!spans.is_empty());
            assert_eq!(spans.first().unwrap().0, 0);
            assert_eq!(spans.last().unwrap().1, line.len());
            for pair in spans.windows(2) {
                assert_eq!(pair[0].1, pair[1].0, "gap or overlap in {line}");
            }
            for &(s, e, _) in &spans {
                assert!(line.is_char_boundary(s) && line.is_char_boundary(e));
            }
        }
    }
}
