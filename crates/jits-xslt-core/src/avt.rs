//! Parser for XSLT 1.0 attribute value templates (XSLT 1.0 §7.6.2).

use std::fmt;

/// One literal run or XPath expression in an attribute value template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AvtPart {
    /// Text copied literally to the result.
    Literal(String),
    /// XPath source between an unescaped pair of braces.
    Expression(String),
}

/// An invalid attribute value template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvtError {
    /// A short explanation of the malformed brace or expression.
    pub message: String,
}

impl fmt::Display for AvtError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for AvtError {}

/// Parses an AVT while respecting XPath string literals inside expressions.
///
/// `{{` and `}}` produce literal braces. A right brace closes an expression
/// only when it is outside both XPath quote styles. XPath 1.0 has no escape
/// syntax for quotes inside a string, so a quote closes the string only when
/// it matches the opening quote.
pub fn parse_avt(source: &str) -> Result<Vec<AvtPart>, AvtError> {
    let chars: Vec<char> = source.chars().collect();
    let mut parts = Vec::new();
    let mut literal = String::new();
    let mut cursor = 0;

    while cursor < chars.len() {
        match chars[cursor] {
            '{' if chars.get(cursor + 1) == Some(&'{') => {
                literal.push('{');
                cursor += 2;
            }
            '}' if chars.get(cursor + 1) == Some(&'}') => {
                literal.push('}');
                cursor += 2;
            }
            '{' => {
                push_literal(&mut parts, &mut literal);
                cursor += 1;
                let start = cursor;
                let mut quote = None;

                while cursor < chars.len() {
                    let current = chars[cursor];
                    if let Some(open_quote) = quote {
                        if current == open_quote {
                            quote = None;
                        }
                    } else {
                        match current {
                            '\'' | '"' => quote = Some(current),
                            '}' => break,
                            '{' => {
                                return Err(AvtError {
                                    message: "unescaped opening brace inside AVT expression"
                                        .to_owned(),
                                });
                            }
                            _ => {}
                        }
                    }
                    cursor += 1;
                }

                if cursor == chars.len() {
                    return Err(AvtError {
                        message: "unmatched opening brace in AVT".to_owned(),
                    });
                }

                let expression: String = chars[start..cursor].iter().collect();
                if expression.trim().is_empty() {
                    return Err(AvtError {
                        message: "empty expression in AVT".to_owned(),
                    });
                }
                parts.push(AvtPart::Expression(expression));
                cursor += 1;
            }
            '}' => {
                return Err(AvtError {
                    message: "unmatched closing brace in AVT".to_owned(),
                });
            }
            other => {
                literal.push(other);
                cursor += 1;
            }
        }
    }

    push_literal(&mut parts, &mut literal);
    Ok(parts)
}

fn push_literal(parts: &mut Vec<AvtPart>, literal: &mut String) {
    if !literal.is_empty() {
        parts.push(AvtPart::Literal(std::mem::take(literal)));
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_avt, AvtPart};

    #[test]
    fn parses_literal_expression_and_escaped_braces() {
        assert_eq!(
            parse_avt("item-{@id}-{{x}}").unwrap(),
            vec![
                AvtPart::Literal("item-".to_owned()),
                AvtPart::Expression("@id".to_owned()),
                AvtPart::Literal("-{x}".to_owned()),
            ]
        );
    }

    #[test]
    fn braces_inside_quoted_xpath_strings_do_not_end_an_expression() {
        assert_eq!(
            parse_avt("{concat('{', @id, '}')}").unwrap(),
            vec![AvtPart::Expression("concat('{', @id, '}')".to_owned())]
        );
    }

    #[test]
    fn parses_adjacent_expressions_and_plain_text() {
        assert_eq!(
            parse_avt("plain text").unwrap(),
            vec![AvtPart::Literal("plain text".to_owned())]
        );
        assert_eq!(
            parse_avt("{a}{b}").unwrap(),
            vec![
                AvtPart::Expression("a".to_owned()),
                AvtPart::Expression("b".to_owned()),
            ]
        );
    }

    #[test]
    fn rejects_unbalanced_and_empty_expressions() {
        assert!(parse_avt("{unclosed").is_err());
        assert!(parse_avt("stray}").is_err());
        assert!(parse_avt("{}").is_err());
        assert!(parse_avt("{   }").is_err());
        assert!(parse_avt("{a{b}}").is_err());
    }
}
