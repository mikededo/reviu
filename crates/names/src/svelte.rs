use std::ops::Range;

use memchr::memmem;

pub(crate) fn store_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('$')
        && !matches!(
            name,
            "state" | "derived" | "props" | "effect" | "bindable" | "inspect" | "host"
        )
}

#[derive(Clone, Copy)]
pub(crate) enum Directive {
    Property,
    Binding,
}

pub(crate) struct Mask {
    pub source: Vec<u8>,
    pub scripts: Vec<Range<usize>>,
    pub modules: Vec<Range<usize>>,
    pub scoped_markup: bool,
    directives: Vec<(Range<usize>, Directive)>,
}

impl Mask {
    pub fn new(source: &[u8]) -> Self {
        let mut mask = Self {
            source: source
                .iter()
                .map(|&b| if matches!(b, b'\n' | b'\r') { b } else { b' ' })
                .collect(),
            scripts: Vec::new(),
            modules: Vec::new(),
            scoped_markup: false,
            directives: Vec::new(),
        };
        let mut i = 0;
        while i < source.len() {
            if source[i..].starts_with(b"<!--") {
                i = after(source, i + 4, b"-->");
            } else if source[i] == b'{' {
                i = mask.expression(source, i);
            } else if source[i] == b'<'
                && source
                    .get(i + 1)
                    .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'/')
            {
                i = mask.tag(source, i);
            } else {
                i += 1;
            }
        }
        mask
    }

    pub fn directive_at(&self, offset: usize) -> Option<Directive> {
        let i = self
            .directives
            .partition_point(|(range, _)| range.end <= offset);
        self.directives
            .get(i)
            .filter(|(range, _)| range.contains(&offset))
            .map(|(_, kind)| *kind)
    }

    fn tag(&mut self, source: &[u8], open: usize) -> usize {
        let start = open + 1 + usize::from(source.get(open + 1) == Some(&b'/'));
        let end = token_end(source, start);
        let name = &source[start..end];
        if std::str::from_utf8(name)
            .ok()
            .and_then(|name| name.chars().next())
            .is_some_and(char::is_uppercase)
            || name.contains(&b'.')
        {
            self.island(source, start..end);
        }
        let mut i = end;
        let mut quote = None;
        while let Some(&b) = source.get(i) {
            match b {
                b'{' => i = self.expression(source, i),
                b'>' if quote.is_none() => break,
                b'\'' | b'"' if quote == Some(b) => {
                    quote = None;
                    i += 1;
                }
                b'\'' | b'"' if quote.is_none() => {
                    quote = Some(b);
                    i += 1;
                }
                b':' if quote.is_none() => i = self.directive(source, i, end),
                _ => i += 1,
            }
        }
        if start == open + 1 && matches!(name, b"script" | b"style") {
            let start = (i + 1).min(source.len());
            let closing: &[u8] = if name == b"script" {
                b"</script"
            } else {
                b"</style"
            };
            let end = memmem::Finder::new(closing)
                .find_iter(&source[start..])
                .map(|offset| start + offset)
                .find(|&offset| {
                    source
                        .get(offset + closing.len())
                        .is_none_or(|b| b.is_ascii_whitespace() || *b == b'>')
                })
                .unwrap_or(source.len());
            if name == b"script" {
                self.source[start..end].copy_from_slice(&source[start..end]);
                self.separator(end);
                if module_attributes(&source[open + 7..i]) {
                    self.modules.push(start..end);
                }
                self.scripts.push(start..end);
            }
            return after(source, end, b">");
        }
        (i + 1).min(source.len())
    }

    fn directive(&mut self, source: &[u8], colon: usize, tag_end: usize) -> usize {
        let prefix = &source[tag_end..colon];
        let kind = prefix
            .rsplit(|b| b.is_ascii_whitespace())
            .next()
            .unwrap_or_default();
        let end = token_end(source, colon + 1);
        if matches!(
            kind,
            b"bind"
                | b"class"
                | b"use"
                | b"transition"
                | b"in"
                | b"out"
                | b"animate"
                | b"let"
                | b"on"
                | b"style"
        ) {
            self.scoped_markup |= kind == b"let";
            let range = colon + 1..end;
            self.island(source, range.clone());
            let next = source[end..]
                .iter()
                .copied()
                .find(|b| !b.is_ascii_whitespace());
            let role = match (kind, next) {
                (b"let", Some(b'=')) | (b"on", _) | (b"bind" | b"class" | b"style", Some(b'=')) => {
                    Some(Directive::Property)
                }
                (b"let", _) => Some(Directive::Binding),
                _ => None,
            };
            if let Some(role) = role {
                self.directives.push((range, role));
            }
        }
        end
    }

    fn expression(&mut self, source: &[u8], open: usize) -> usize {
        let close = expression_end(source, open + 1);
        let mut start = open + 1;
        if let Some(prefix @ (b'#' | b':' | b'/' | b'@')) = source.get(start).copied() {
            let keyword_end = token_end(source, start + 1);
            let keyword = &source[start + 1..keyword_end];
            self.scoped_markup |= matches!(
                keyword,
                b"each" | b"await" | b"then" | b"catch" | b"snippet" | b"const"
            );
            start = if prefix == b'/' { close } else { keyword_end };
        }
        if start < close {
            self.source[start..close].copy_from_slice(&source[start..close]);
            self.separator(start - 1);
            self.separator(close);
        }
        (close + 1).min(source.len())
    }

    fn island(&mut self, source: &[u8], range: Range<usize>) {
        self.source[range.clone()].copy_from_slice(&source[range.clone()]);
        self.separator(range.start.saturating_sub(1));
        self.separator(range.end);
    }

    fn separator(&mut self, at: usize) {
        if let Some(b @ b' ') = self.source.get_mut(at) {
            *b = b';';
        }
    }
}

fn module_attributes(mut input: &[u8]) -> bool {
    while !input.is_empty() {
        let start = input.trim_ascii_start();
        let end = start
            .iter()
            .position(|b| b.is_ascii_whitespace() || matches!(b, b'=' | b'/'))
            .unwrap_or(start.len());
        let name = &start[..end];
        input = start[end..].trim_ascii_start();
        if name.is_empty() {
            return false;
        }
        let Some(value) = input.strip_prefix(b"=") else {
            if name == b"module" {
                return true;
            }
            continue;
        };
        let value = value.trim_ascii_start();
        let (value, rest) = match value {
            [quote @ (b'\'' | b'"'), rest @ ..] => {
                let Some(end) = rest.iter().position(|b| b == quote) else {
                    return false;
                };
                (&rest[..end], &rest[end + 1..])
            }
            _ => {
                let end = value
                    .iter()
                    .position(u8::is_ascii_whitespace)
                    .unwrap_or(value.len());
                value.split_at(end)
            }
        };
        if name == b"context" && value == b"module" {
            return true;
        }
        input = rest;
    }
    false
}

fn token_end(source: &[u8], start: usize) -> usize {
    start
        + source[start..]
            .iter()
            .take_while(|&&b| {
                b.is_ascii_alphanumeric()
                    || matches!(b, b'_' | b'$' | b'-' | b'.' | b':')
                    || b >= 0x80
            })
            .count()
}

fn after(source: &[u8], start: usize, delimiter: &[u8]) -> usize {
    memmem::find(&source[start..], delimiter)
        .map_or(source.len(), |offset| start + offset + delimiter.len())
}

fn expression_end(source: &[u8], mut i: usize) -> usize {
    let mut stack = vec![b'}'];
    while let Some(&b) = source.get(i) {
        if stack.last() == Some(&b'`') {
            match b {
                b'\\' => {
                    i += 2;
                    continue;
                }
                b'`' => {
                    stack.pop();
                }
                b'$' if source.get(i + 1) == Some(&b'{') => {
                    stack.push(b'}');
                    i += 1;
                }
                _ => {}
            }
        } else {
            match b {
                b'}' => {
                    stack.pop();
                    if stack.is_empty() {
                        return i;
                    }
                }
                b'{' => stack.push(b'}'),
                b'`' => stack.push(b'`'),
                b'\'' | b'"' => {
                    i = quoted_end(source, i + 1, b);
                    continue;
                }
                b'/' if source.get(i + 1) == Some(&b'/') => {
                    i = after(source, i + 2, b"\n");
                    continue;
                }
                b'/' if source.get(i + 1) == Some(&b'*') => {
                    i = after(source, i + 2, b"*/");
                    continue;
                }
                _ => {}
            }
        }
        i += 1;
    }
    source.len()
}

fn quoted_end(source: &[u8], mut i: usize, quote: u8) -> usize {
    while let Some(&b) = source.get(i) {
        i += 1;
        if b == quote {
            break;
        }
        if b == b'\\' {
            i += 1;
        }
    }
    i
}
