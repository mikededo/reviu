//! What the links and short references in a pull request's description point at.

use std::ops::Range;

const GITHUB: &str = "github.com";
const LINEAR: &str = "linear.app";
const SHORT_COMMIT: usize = 7;
const MAX_LOGIN: usize = 39;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    GitHub,
    Linear,
    Person,
}

impl Place {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::GitHub => "github",
            Self::Linear => "linear",
            Self::Person => "person",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    pub place: Place,
    /// What to read in place of an address nobody gave a text to.
    pub short: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mention {
    pub at: Range<usize>,
    pub url: String,
}

struct Address<'a> {
    host: &'a str,
    path: Vec<&'a str>,
    fragment: &'a str,
}

fn address(url: &str) -> Option<Address<'_>> {
    let (scheme, rest) = url.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
        return None;
    }
    let (rest, fragment) = rest.split_once('#').unwrap_or((rest, ""));
    let rest = rest.split('?').next().unwrap_or(rest);
    let mut parts = rest.split('/');
    let host = parts.next()?;
    Some(Address {
        host: host
            .get(..4)
            .filter(|www| www.eq_ignore_ascii_case("www."))
            .map_or(host, |www| &host[www.len()..]),
        path: parts.filter(|part| !part.is_empty()).collect(),
        fragment,
    })
}

/// What `url` points at, read from the pull request at `page`.
pub fn reference(url: &str, page: &str) -> Option<Reference> {
    let target = address(url)?;
    if target.host.eq_ignore_ascii_case(LINEAR) {
        let short = match target.path[..] {
            [_, "issue", id] | [_, "issue", id, _] => Some(id.to_ascii_uppercase()),
            _ => None,
        };
        return Some(Reference {
            place: Place::Linear,
            short,
        });
    }
    let home = address(page);
    let same_host = home
        .as_ref()
        .is_some_and(|home| home.host.eq_ignore_ascii_case(target.host));
    if !same_host && !target.host.eq_ignore_ascii_case(GITHUB) {
        return None;
    }
    if target.path.len() == 1 {
        return Some(Reference {
            place: Place::Person,
            short: None,
        });
    }
    let repository = match target.path[..] {
        [owner, name, ..]
            if home
                .filter(|_| same_host)
                .is_some_and(|home| is_repository(&home, owner, name)) =>
        {
            String::new()
        }
        [owner, name, ..] => format!("{owner}/{name}"),
        _ => String::new(),
    };
    let short = match target.path[..] {
        [_, _, "pull" | "issues" | "discussions", number] if is_number(number) => {
            let comment = if target.fragment.is_empty() {
                ""
            } else {
                " (comentario)"
            };
            Some(format!("{repository}#{number}{comment}"))
        }
        [_, _, "commit", hash]
            if hash.len() >= SHORT_COMMIT && hash.bytes().all(|byte| byte.is_ascii_hexdigit()) =>
        {
            let hash = &hash[..SHORT_COMMIT];
            Some(if repository.is_empty() {
                hash.to_string()
            } else {
                format!("{repository}@{hash}")
            })
        }
        _ => None,
    };
    Some(Reference {
        place: Place::GitHub,
        short,
    })
}

fn is_repository(page: &Address, owner: &str, name: &str) -> bool {
    matches!(page.path[..], [own, repository, ..]
        if own.eq_ignore_ascii_case(owner) && repository.eq_ignore_ascii_case(name))
}

fn is_number(text: &str) -> bool {
    !text.starts_with('0') && !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// The `#12`, `owner/repo#12` and `@login` in a text without links or code, as
/// GitHub reads them in the pull request at `page`.
pub fn mentions(text: &str, page: &str) -> Vec<Mention> {
    let Some(home) = address(page) else {
        return Vec::new();
    };
    let [owner, name, ..] = home.path[..] else {
        return Vec::new();
    };
    let site = format!("https://{}", home.host);
    let mut found: Vec<Mention> = Vec::new();
    for (sign, mark) in text.match_indices(['#', '@']) {
        let floor = found.last().map_or(0, |last| last.at.end);
        if sign < floor {
            continue;
        }
        let after = &text[sign + 1..];
        let mention = if mark == "#" {
            numbered(&text[floor..sign], after).map(|(repository, digits)| Mention {
                at: sign - repository.len()..sign + 1 + digits.len(),
                url: if repository.is_empty() {
                    format!("{site}/{owner}/{name}/issues/{digits}")
                } else {
                    format!("{site}/{repository}/issues/{digits}")
                },
            })
        } else {
            login(&text[floor..sign], after).map(|login| Mention {
                at: sign..sign + 1 + login.len(),
                url: format!("{site}/{login}"),
            })
        };
        found.extend(mention);
    }
    found
}

fn joins_word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '/' | '&' | '#' | '@' | '-' | '.')
}

fn numbered<'a>(before: &'a str, after: &'a str) -> Option<(&'a str, &'a str)> {
    let digits = leading(after, |c| c.is_ascii_digit());
    let next = after[digits.len()..].chars().next();
    if !is_number(digits) || next.is_some_and(|c| c.is_alphanumeric() || c == '_') {
        return None;
    }
    let start = before
        .rfind(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/')))
        .map_or(0, |at| {
            at + before[at..].chars().next().map_or(0, char::len_utf8)
        });
    let repository = &before[start..];
    if repository.is_empty() {
        return (!before.ends_with(joins_word)).then_some(("", digits));
    }
    let (owner, name) = repository.split_once('/')?;
    let whole = is_login(owner) && !name.is_empty() && !name.contains('/');
    (whole && !before[..start].ends_with(joins_word)).then_some((repository, digits))
}

fn login<'a>(before: &str, after: &'a str) -> Option<&'a str> {
    let login = leading(after, |c| c.is_ascii_alphanumeric() || c == '-');
    let next = after[login.len()..].chars().next();
    (is_login(login)
        && !before.ends_with(joins_word)
        && !next.is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '/' | '@')))
    .then_some(login)
}

fn is_login(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= MAX_LOGIN
        && !text.starts_with('-')
        && !text.ends_with('-')
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

fn leading(text: &str, belongs: impl Fn(char) -> bool) -> &str {
    &text[..text.find(|c| !belongs(c)).unwrap_or(text.len())]
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "https://github.com/acme/app/pull/214";

    fn short(url: &str) -> Option<(Place, Option<String>)> {
        reference(url, PAGE).map(|found| (found.place, found.short))
    }

    #[test]
    fn addresses_shorten_to_what_github_and_linear_call_them() {
        for (url, place, expected) in [
            (
                "https://github.com/acme/app/pull/12",
                Place::GitHub,
                Some("#12"),
            ),
            (
                "https://www.github.com/Acme/App/issues/12?x=1",
                Place::GitHub,
                Some("#12"),
            ),
            (
                "https://github.com/acme/app/pull/12#issuecomment-1",
                Place::GitHub,
                Some("#12 (comentario)"),
            ),
            (
                "https://github.com/acme/web/discussions/3",
                Place::GitHub,
                Some("acme/web#3"),
            ),
            (
                "https://github.com/acme/app/commit/0123456789abcdef",
                Place::GitHub,
                Some("0123456"),
            ),
            (
                "https://github.com/acme/web/commit/0123456789abcdef",
                Place::GitHub,
                Some("acme/web@0123456"),
            ),
            (
                "https://github.com/acme/app/pull/12/files",
                Place::GitHub,
                None,
            ),
            ("https://github.com/acme/app", Place::GitHub, None),
            ("https://github.com/laura-g", Place::Person, None),
            (
                "https://linear.app/acme/issue/ENV-7/el-cupon",
                Place::Linear,
                Some("ENV-7"),
            ),
            (
                "https://linear.app/acme/issue/ENV-7#comment-1",
                Place::Linear,
                Some("ENV-7"),
            ),
            (
                "https://linear.app/acme/project/envios",
                Place::Linear,
                None,
            ),
        ] {
            assert_eq!(
                short(url),
                Some((place, expected.map(str::to_owned))),
                "{url}"
            );
        }
        for url in [
            "https://example.test/acme/app/pull/12",
            "https://notgithub.com/acme/app/pull/12",
            "https://github.com.example.test/acme/app/pull/12",
            "mailto:a@example.test",
            "docs/guide.md",
        ] {
            assert_eq!(short(url), None, "{url}");
        }
    }

    #[test]
    fn a_company_server_is_github_too() {
        let page = "https://git.acme.test/web/app/pull/2";
        let found = reference("https://git.acme.test/web/app/issues/1", page);
        assert_eq!(found.and_then(|found| found.short), Some("#1".into()));
        let public = reference("https://github.com/web/app/issues/1", page);
        assert_eq!(
            public.and_then(|found| found.short),
            Some("web/app#1".into())
        );
        assert_eq!(
            mentions("#1", page)[0].url,
            "https://git.acme.test/web/app/issues/1"
        );
    }

    #[test]
    fn short_references_and_people_are_found_where_github_finds_them() {
        let text = "Cierra #12, (acme/web#3) y lo pidió @laura-g. ¿Y #4?";
        let found: Vec<_> = mentions(text, PAGE)
            .into_iter()
            .map(|mention| (text[mention.at].to_string(), mention.url))
            .collect();
        let expected = [
            ("#12", "https://github.com/acme/app/issues/12"),
            ("acme/web#3", "https://github.com/acme/web/issues/3"),
            ("@laura-g", "https://github.com/laura-g"),
            ("#4", "https://github.com/acme/app/issues/4"),
        ]
        .map(|(text, url)| (text.to_string(), url.to_string()));
        assert_eq!(found, expected);
    }

    #[test]
    fn text_that_only_looks_like_a_reference_is_left_alone() {
        for text in [
            "#",
            "#0",
            "#012",
            "#12px",
            "#1e1e1e",
            "ñ#12",
            "a/b/c#1",
            "##12",
            "&#39;",
            "a@example.test",
            "@types/node",
            "zod@next",
            "@",
            "@-a",
            "@a_b",
            "ruta/@a",
        ] {
            assert_eq!(mentions(text, PAGE), [], "{text}");
        }
        assert_eq!(mentions("#12", ""), []);
    }
}
