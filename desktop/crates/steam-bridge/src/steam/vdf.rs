//! VDF keys are case insensitive. Launch options must be edited in place so that unrelated
//! duplicate keys, comments, unknown escapes and whitespace survive a round trip.
use anyhow::{Result, bail, ensure};
use serde_json::Value;

enum Node {
    String(String),
    Object(Vec<Field>, usize),
}

struct Field {
    key: String,
    start: usize,
    value_start: usize,
    value: Node,
    end: usize,
}

impl Node {
    fn json(self) -> Value {
        match self {
            Self::String(s) => Value::String(s),
            Self::Object(fields, _) => Value::Object(
                fields
                    .into_iter()
                    .map(|f| (f.key.to_ascii_lowercase(), f.value.json()))
                    .collect(),
            ),
        }
    }
}

struct Reader<'a> {
    text: &'a str,
    pos: usize,
}

impl Reader<'_> {
    fn skip(&mut self) -> usize {
        loop {
            let rest = self.text[self.pos..]
                .trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
            self.pos = self.text.len() - rest.len();
            if !rest.starts_with("//") {
                return self.pos;
            }
            self.pos += rest.find('\n').unwrap_or(rest.len());
        }
    }

    fn string(&mut self) -> Result<String> {
        let rest = &self.text[self.pos..];
        if !rest.starts_with('"') {
            let len = rest
                .find(|c: char| c.is_whitespace() || c == '{' || c == '}')
                .unwrap_or(rest.len());
            ensure!(len != 0, "Steam 设置缺少键或值。");
            self.pos += len;
            return Ok(rest[..len].to_owned());
        }
        let mut text = String::new();
        let mut chars = rest[1..].chars();
        while let Some(c) = chars.next() {
            match c {
                '"' => {
                    self.pos += rest.len() - chars.as_str().len();
                    return Ok(text);
                }
                '\\' => match chars.next() {
                    Some(c @ ('\\' | '"')) => text.push(c),
                    Some('n') => text.push('\n'),
                    Some('t') => text.push('\t'),
                    Some(other) => {
                        text.push('\\');
                        text.push(other);
                    }
                    None => break,
                },
                c => text.push(c),
            }
        }
        bail!("Steam 设置中的字符串不完整。")
    }

    fn object(&mut self, depth: usize) -> Result<Node> {
        ensure!(depth <= 64, "Steam 设置嵌套过深。");
        let mut fields = Vec::new();
        loop {
            let start = self.skip();
            if self.pos == self.text.len() || self.text.as_bytes()[self.pos] == b'}' {
                ensure!(
                    (depth == 0) == (self.pos == self.text.len()),
                    "Steam 设置中的括号不匹配。"
                );
                self.pos += usize::from(depth != 0);
                return Ok(Node::Object(fields, start));
            }
            let key = self.string()?;
            let value_start = self.skip();
            let value = if self.text[self.pos..].starts_with('{') {
                self.pos += 1;
                self.object(depth + 1)?
            } else {
                Node::String(self.string()?)
            };
            fields.push(Field {
                key,
                start,
                value_start,
                value,
                end: self.pos,
            });
        }
    }
}

pub fn parse(text: &str) -> Result<Value> {
    Ok(Reader { text, pos: 0 }.object(0)?.json())
}

fn quote(text: &str) -> String {
    format!(
        "\"{}\"",
        text.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n")
            .replace('\t', "\\t")
    )
}

pub fn render(value: &Value) -> String {
    fn write(text: &mut String, value: &Value, indent: &str) {
        let Some(map) = value.as_object() else { return };
        for (key, item) in map {
            text.push_str(&format!("{indent}{}", quote(key)));
            if item.is_object() {
                text.push_str(&format!("\r\n{indent}{{\r\n"));
                write(text, item, &format!("{indent}\t"));
                text.push_str(&format!("{indent}}}\r\n"));
            } else {
                let scalar = item
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| item.to_string());
                text.push_str(&format!("\t{}\r\n", quote(&scalar)));
            }
        }
    }
    let mut text = String::new();
    write(&mut text, value, "");
    text
}

pub(super) struct OptionField {
    pub value: Option<String>,
    start: usize,
    value_start: usize,
    end: usize,
    missing: Vec<String>,
}

impl OptionField {
    pub fn locate(text: &str, app_id: u32) -> Result<Self> {
        let id = app_id.to_string();
        let keys = [
            "UserLocalConfigStore",
            "Software",
            "Valve",
            "Steam",
            "apps",
            &id,
            "LaunchOptions",
        ];
        let root = Reader { text, pos: 0 }.object(0)?;
        let mut node = &root;
        for (depth, key) in keys.iter().enumerate() {
            let Node::Object(fields, close) = node else {
                bail!("Steam 用户设置结构无效。")
            };
            let mut matches = fields
                .iter()
                .filter(|field| field.key.eq_ignore_ascii_case(key));
            let Some(field) = matches.next() else {
                return Ok(Self {
                    value: None,
                    start: *close,
                    value_start: *close,
                    end: *close,
                    missing: keys[depth..].iter().map(|s| s.to_string()).collect(),
                });
            };
            ensure!(
                matches.next().is_none(),
                "Steam 启动设置有重复键，已停止修改。"
            );
            node = &field.value;
            if depth + 1 == keys.len() {
                let Node::String(value) = node else {
                    bail!("Steam 启动选项应为字符串。")
                };
                return Ok(Self {
                    value: Some(value.clone()),
                    start: field.start,
                    value_start: field.value_start,
                    end: field.end,
                    missing: vec![],
                });
            }
        }
        unreachable!("the launch option path is nonempty")
    }

    pub fn edit(&self, text: &str, value: Option<&str>) -> String {
        let mut updated = text.to_string();
        if let Some(value) = value {
            let mut replacement = quote(value);
            if let Some((name, parents)) = self.missing.split_last() {
                replacement = format!("{}\t{replacement}", quote(name));
                for parent in parents.iter().rev() {
                    replacement = format!("{} {{ {replacement} }}", quote(parent));
                }
                let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
                replacement = format!("{newline}\t{replacement}{newline}");
            }
            updated.replace_range(self.value_start..self.end, &replacement);
        } else {
            updated.replace_range(self.start..self.end, "");
        }
        updated
    }
}
