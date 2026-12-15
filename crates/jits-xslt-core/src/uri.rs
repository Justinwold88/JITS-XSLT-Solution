//! URI-reference resolution shared by stylesheet compilation and later `document()` support.

use std::fmt;

/// A malformed or unresolvable URI reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UriError(pub String);

impl fmt::Display for UriError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for UriError {}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct UriReference {
    scheme: Option<String>,
    authority: Option<String>,
    path: String,
    query: Option<String>,
    fragment: Option<String>,
}

impl UriReference {
    fn parse(input: &str) -> Result<Self, UriError> {
        if input.chars().any(char::is_control) || input.contains(' ') {
            return Err(UriError(
                "URI reference contains a space or control character".into(),
            ));
        }

        let (without_fragment, fragment) = match input.split_once('#') {
            Some((head, tail)) => (head, Some(tail.to_owned())),
            None => (input, None),
        };
        let (without_query, query) = match without_fragment.split_once('?') {
            Some((head, tail)) => (head, Some(tail.to_owned())),
            None => (without_fragment, None),
        };

        let colon = without_query.find(':');
        let slash = without_query.find('/');
        let scheme = colon
            .filter(|&index| match slash {
                None => true,
                Some(slash_index) => index < slash_index,
            })
            .map(|index| &without_query[..index]);
        let (scheme, after_scheme) = match scheme {
            Some(candidate) => {
                if !valid_scheme(candidate) {
                    return Err(UriError(format!("invalid URI scheme: {candidate}")));
                }
                (
                    Some(candidate.to_owned()),
                    &without_query[candidate.len() + 1..],
                )
            }
            None => (None, without_query),
        };

        let (authority, path) = if let Some(after_slashes) = after_scheme.strip_prefix("//") {
            match after_slashes.find('/') {
                Some(index) => (
                    Some(after_slashes[..index].to_owned()),
                    after_slashes[index..].to_owned(),
                ),
                None => (Some(after_slashes.to_owned()), String::new()),
            }
        } else {
            (None, after_scheme.to_owned())
        };

        Ok(Self {
            scheme,
            authority,
            path,
            query,
            fragment,
        })
    }

    fn serialize(&self) -> String {
        let mut result = String::new();
        if let Some(scheme) = &self.scheme {
            result.push_str(scheme);
            result.push(':');
        }
        if let Some(authority) = &self.authority {
            result.push_str("//");
            result.push_str(authority);
        }
        result.push_str(&self.path);
        if let Some(query) = &self.query {
            result.push('?');
            result.push_str(query);
        }
        if let Some(fragment) = &self.fragment {
            result.push('#');
            result.push_str(fragment);
        }
        result
    }
}

fn valid_scheme(scheme: &str) -> bool {
    let mut bytes = scheme.bytes();
    matches!(bytes.next(), Some(b'A'..=b'Z' | b'a'..=b'z'))
        && bytes.all(|byte| {
            matches!(
                byte,
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'+' | b'.' | b'-'
            )
        })
}

/// Resolves `href` against `base_uri` using RFC 3986 §5.2.
///
/// When there is no base, an absolute URI is normalized normally. A non-empty
/// rootless relative path is normalized while retaining leading `../`
/// segments that cannot be resolved. Empty references and scheme-less paths
/// beginning with `/` require a base and return an error. Query and fragment
/// components from `href` are preserved; a base fragment is never inherited.
pub fn resolve_relative_uri(base_uri: Option<&str>, href: &str) -> Result<String, UriError> {
    let reference = UriReference::parse(href)?;

    let Some(base_uri) = base_uri else {
        if reference.scheme.is_some() {
            let mut absolute = reference;
            absolute.path = normalize_path(&absolute.path);
            return Ok(absolute.serialize());
        }
        if reference.path.is_empty() || reference.path.starts_with('/') {
            return Err(UriError(
                "this URI reference needs a base URI to be resolved".to_owned(),
            ));
        }
        let mut relative = reference;
        relative.path = normalize_rootless_path(&relative.path);
        return Ok(relative.serialize());
    };

    let base = UriReference::parse(base_uri)?;
    let target = if reference.scheme.is_some() {
        let mut absolute = reference;
        absolute.path = normalize_path(&absolute.path);
        absolute
    } else {
        let mut target = UriReference {
            scheme: base.scheme.clone(),
            authority: None,
            path: String::new(),
            query: None,
            fragment: reference.fragment.clone(),
        };

        if reference.authority.is_some() {
            target.authority = reference.authority;
            target.path = remove_dot_segments(&reference.path);
            target.query = reference.query;
        } else if reference.path.is_empty() {
            target.authority = base.authority.clone();
            target.path = base.path.clone();
            target.query = reference.query.or(base.query.clone());
        } else {
            target.authority = base.authority.clone();
            if reference.path.starts_with('/') {
                target.path = remove_dot_segments(&reference.path);
            } else {
                let merged = merge_paths(&base, &reference.path);
                target.path = if merged.starts_with('/') {
                    remove_dot_segments(&merged)
                } else {
                    normalize_rootless_path(&merged)
                };
            }
            target.query = reference.query;
        }
        target
    };

    Ok(target.serialize())
}

fn merge_paths(base: &UriReference, reference_path: &str) -> String {
    if base.authority.is_some() && base.path.is_empty() {
        return format!("/{reference_path}");
    }
    match base.path.rfind('/') {
        Some(index) => format!("{}{reference_path}", &base.path[..=index]),
        None => reference_path.to_owned(),
    }
}

fn normalize_path(path: &str) -> String {
    if path.starts_with('/') {
        remove_dot_segments(path)
    } else {
        normalize_rootless_path(path)
    }
}

/// RFC 3986 §5.2.4 dot-segment removal for rooted paths.
fn remove_dot_segments(path: &str) -> String {
    let mut input = path.to_owned();
    let mut output = String::new();

    while !input.is_empty() {
        if input.starts_with("../") {
            input.replace_range(..3, "");
        } else if input.starts_with("./") {
            input.replace_range(..2, "");
        } else if input.starts_with("/./") {
            input.replace_range(..3, "/");
        } else if input == "/." {
            input.replace_range(.., "/");
        } else if input.starts_with("/../") {
            input.replace_range(..4, "/");
            remove_last_segment(&mut output);
        } else if input == "/.." {
            input.replace_range(.., "/");
            remove_last_segment(&mut output);
        } else if input == "." || input == ".." {
            input.clear();
        } else {
            let boundary = if let Some(stripped) = input.strip_prefix('/') {
                stripped.find('/').map(|index| index + 1)
            } else {
                input.find('/')
            };
            let length = boundary.unwrap_or(input.len());
            output.push_str(&input[..length]);
            input.replace_range(..length, "");
        }
    }

    output
}

fn remove_last_segment(output: &mut String) {
    if let Some(slash) = output.rfind('/') {
        output.truncate(slash);
    } else {
        output.clear();
    }
}

fn normalize_rootless_path(path: &str) -> String {
    let trailing = path.ends_with('/') || path.ends_with("/.");
    let mut segments: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            "." => {}
            ".." => {
                if segments
                    .last()
                    .is_some_and(|last| !last.is_empty() && *last != "..")
                {
                    segments.pop();
                } else {
                    segments.push("..");
                }
            }
            other => segments.push(other),
        }
    }
    let mut result = segments.join("/");
    if trailing && !result.ends_with('/') {
        result.push('/');
    }
    result
}

#[cfg(test)]
mod tests {
    use super::resolve_relative_uri;

    #[test]
    fn resolves_rfc3986_reference_examples() {
        let base = "http://a/b/c/d;p?q#old";
        let cases = [
            ("g:h", "g:h"),
            ("g", "http://a/b/c/g"),
            ("./g", "http://a/b/c/g"),
            ("g/", "http://a/b/c/g/"),
            ("/g", "http://a/g"),
            ("//g", "http://g"),
            ("?y", "http://a/b/c/d;p?y"),
            ("g?y", "http://a/b/c/g?y"),
            ("#s", "http://a/b/c/d;p?q#s"),
            ("g#s", "http://a/b/c/g#s"),
            (".", "http://a/b/c/"),
            ("..", "http://a/b/"),
            ("../g", "http://a/b/g"),
            ("../../../g", "http://a/g"),
            ("/./g", "http://a/g"),
            ("/../g", "http://a/g"),
            ("http://a/b/./c/../d", "http://a/b/d"),
        ];

        for (reference, expected) in cases {
            assert_eq!(
                resolve_relative_uri(Some(base), reference).unwrap(),
                expected
            );
        }
    }

    #[test]
    fn handles_rootless_paths_without_a_base() {
        assert_eq!(
            resolve_relative_uri(None, "common.xsl").unwrap(),
            "common.xsl"
        );
        assert_eq!(
            resolve_relative_uri(None, "sub/../common.xsl").unwrap(),
            "common.xsl"
        );
        assert_eq!(
            resolve_relative_uri(None, "../../common.xsl").unwrap(),
            "../../common.xsl"
        );
        assert_eq!(
            resolve_relative_uri(Some("sub/part.xsl"), "common.xsl").unwrap(),
            "sub/common.xsl"
        );
        assert!(resolve_relative_uri(None, "").is_err());
        assert!(resolve_relative_uri(None, "/root.xsl").is_err());
        assert!(resolve_relative_uri(None, "//host/root.xsl").is_err());
    }

    #[test]
    fn preserves_reference_fragment_and_drops_base_fragment() {
        assert_eq!(
            resolve_relative_uri(Some("http://a/x/base.xsl#old"), "child.xsl#part").unwrap(),
            "http://a/x/child.xsl#part"
        );
        assert_eq!(
            resolve_relative_uri(Some("http://a/x/base.xsl#old"), "child.xsl").unwrap(),
            "http://a/x/child.xsl"
        );
        assert_eq!(
            resolve_relative_uri(Some("http://a/x/base.xsl#old"), "").unwrap(),
            "http://a/x/base.xsl"
        );
    }

    #[test]
    fn normalizes_dot_segments_in_rootless_absolute_uri_paths() {
        assert_eq!(
            resolve_relative_uri(None, "urn:example:a/../b").unwrap(),
            "urn:b"
        );
    }
}
