//! XSLT 1.0 `format-number()` support over merged decimal formats.

use crate::compile::DecimalFormat;

#[derive(Debug)]
struct Subpattern {
    prefix: String,
    suffix: String,
    min_integer: usize,
    min_fraction: usize,
    max_fraction: usize,
    grouping: usize,
    scale: f64,
}

pub(crate) fn format_number(
    value: f64,
    pattern: &str,
    format: &DecimalFormat,
) -> Result<String, String> {
    if value.is_nan() {
        return Ok(format.nan.clone());
    }
    if value.is_infinite() {
        let (prefix, suffix) = if value.is_sign_negative() {
            match split_subpatterns(pattern, format.pattern_separator)?.1 {
                Some(negative) => {
                    let negative = parse_subpattern(negative, format)?;
                    (negative.prefix, negative.suffix)
                }
                None => (format.minus_sign.to_string(), String::new()),
            }
        } else {
            let positive = parse_subpattern(
                split_subpatterns(pattern, format.pattern_separator)?.0,
                format,
            )?;
            (positive.prefix, positive.suffix)
        };
        return Ok(format!("{prefix}{}{suffix}", format.infinity));
    }

    let (positive_source, negative_source) = split_subpatterns(pattern, format.pattern_separator)?;
    let positive = parse_subpattern(positive_source, format)?;
    let negative = negative_source
        .map(|source| parse_subpattern(source, format))
        .transpose()?;
    let is_negative = value.is_sign_negative() && value != 0.0;
    let selected = if is_negative {
        negative.as_ref().unwrap_or(&positive)
    } else {
        &positive
    };
    let mut prefix = selected.prefix.clone();
    if is_negative && negative.is_none() {
        prefix.insert(0, format.minus_sign);
    }

    let scaled = value.abs() * selected.scale;
    let precision = 10_f64.powi(selected.max_fraction as i32);
    let rounded = (scaled * precision).round_ties_even() / precision;
    if !rounded.is_finite() {
        return Ok(format!(
            "{prefix}{}{suffix}",
            format.infinity,
            suffix = selected.suffix
        ));
    }
    let fixed = format!("{:.*}", selected.max_fraction, rounded);
    let (integer, fraction) = fixed.split_once('.').unwrap_or((&fixed, ""));
    let mut integer = integer.to_owned();
    if integer.len() < selected.min_integer {
        integer.insert_str(0, &"0".repeat(selected.min_integer - integer.len()));
    }
    if selected.grouping > 0 {
        integer = group_integer(&integer, selected.grouping, format.grouping_separator);
    }
    let mut fraction = fraction.to_owned();
    while fraction.len() > selected.min_fraction && fraction.ends_with('0') {
        fraction.pop();
    }
    let localized_integer = localize_digits(&integer, format.zero_digit);
    let localized_fraction = localize_digits(&fraction, format.zero_digit);
    let number = if localized_fraction.is_empty() {
        localized_integer
    } else {
        format!(
            "{localized_integer}{}{localized_fraction}",
            format.decimal_separator
        )
    };
    Ok(format!("{prefix}{number}{}", selected.suffix))
}

fn split_subpatterns(pattern: &str, separator: char) -> Result<(&str, Option<&str>), String> {
    let mut quoted = false;
    let mut chars = pattern.char_indices().peekable();
    while let Some((index, ch)) = chars.next() {
        if ch == '\'' {
            if chars.peek().is_some_and(|(_, next)| *next == '\'') {
                chars.next();
            } else {
                quoted = !quoted;
            }
        } else if ch == separator && !quoted {
            let end = index + ch.len_utf8();
            if pattern[end..].contains(separator) {
                return Err("decimal format pattern has more than two subpatterns".to_owned());
            }
            return Ok((&pattern[..index], Some(&pattern[end..])));
        }
    }
    if quoted {
        return Err("unterminated quote in decimal format pattern".to_owned());
    }
    Ok((pattern, None))
}

fn parse_subpattern(source: &str, format: &DecimalFormat) -> Result<Subpattern, String> {
    let characters = source.char_indices().collect::<Vec<_>>();
    let mut quoted = false;
    let mut first = None;
    let mut last = None;
    let mut decimal_at = None;
    let mut last_grouping = None;
    let mut scale = 1.0;
    let mut suffix_start = source.len();
    let mut index = 0;
    while index < characters.len() {
        let (byte, ch) = characters[index];
        if ch == '\'' {
            if index + 1 < characters.len() && characters[index + 1].1 == '\'' {
                index += 2;
                continue;
            }
            quoted = !quoted;
            index += 1;
            continue;
        }
        if !quoted && is_digit_placeholder(ch, format) {
            first.get_or_insert(byte);
            last = Some(byte + ch.len_utf8());
        } else if !quoted && ch == format.decimal_separator {
            first.get_or_insert(byte);
            decimal_at = Some(byte);
            last = Some(byte + ch.len_utf8());
        } else if !quoted && ch == format.grouping_separator {
            first.get_or_insert(byte);
            last_grouping = Some(byte);
            last = Some(byte + ch.len_utf8());
        } else if !quoted && ch == format.percent {
            scale *= 100.0;
            if first.is_some() {
                suffix_start = byte;
                break;
            }
        } else if !quoted && ch == format.per_mille {
            scale *= 1000.0;
            if first.is_some() {
                suffix_start = byte;
                break;
            }
        } else if first.is_some() && !quoted {
            suffix_start = byte;
            break;
        }
        index += 1;
    }
    if quoted {
        return Err("unterminated quote in decimal format pattern".to_owned());
    }
    let first =
        first.ok_or_else(|| "decimal format pattern has no digit placeholders".to_owned())?;
    let last = last.unwrap_or(first);
    if suffix_start == source.len() {
        suffix_start = last;
    }
    let prefix_end = first;
    let prefix = unquote(&source[..prefix_end])?;
    let suffix = unquote(&source[suffix_start..])?;
    let skeleton = &source[first..last];
    let (integer_pattern, fraction_pattern) = skeleton
        .split_once(format.decimal_separator)
        .unwrap_or((skeleton, ""));
    let integer_placeholders = integer_pattern
        .chars()
        .filter(|ch| is_digit_placeholder(*ch, format))
        .count();
    let min_integer = integer_pattern
        .chars()
        .filter(|ch| *ch == format.zero_digit)
        .count();
    let min_fraction = fraction_pattern
        .chars()
        .filter(|ch| *ch == format.zero_digit)
        .count();
    let max_fraction = fraction_pattern
        .chars()
        .filter(|ch| is_digit_placeholder(*ch, format))
        .count();
    if integer_placeholders == 0 || min_integer > integer_placeholders {
        return Err("invalid integer part in decimal format pattern".to_owned());
    }
    if max_fraction > 100 {
        return Err("decimal format pattern requests too many fraction digits".to_owned());
    }
    let grouping = last_grouping
        .filter(|position| *position >= first && *position < last)
        .map(|position| {
            let end = decimal_at.unwrap_or(last);
            source[position + format.grouping_separator.len_utf8()..end]
                .chars()
                .filter(|ch| is_digit_placeholder(*ch, format))
                .count()
        })
        .unwrap_or(0);
    Ok(Subpattern {
        prefix,
        suffix,
        min_integer,
        min_fraction,
        max_fraction,
        grouping,
        scale,
    })
}

fn is_digit_placeholder(character: char, format: &DecimalFormat) -> bool {
    character == format.digit || character == format.zero_digit
}

fn unquote(source: &str) -> Result<String, String> {
    let mut output = String::new();
    let mut quoted = false;
    let mut chars = source.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\'' {
            if chars.peek() == Some(&'\'') {
                chars.next();
                output.push('\'');
            } else {
                quoted = !quoted;
            }
        } else {
            output.push(ch);
        }
    }
    if quoted {
        Err("unterminated quote in decimal format pattern".to_owned())
    } else {
        Ok(output)
    }
}

fn group_integer(source: &str, stride: usize, separator: char) -> String {
    if stride == 0 || source.len() <= stride {
        return source.to_owned();
    }
    let mut result = String::with_capacity(source.len() + source.len() / stride);
    let length = source.chars().count();
    for (index, character) in source.chars().enumerate() {
        if index > 0 && (length - index) % stride == 0 {
            result.push(separator);
        }
        result.push(character);
    }
    result
}

fn localize_digits(source: &str, zero: char) -> String {
    source
        .chars()
        .map(|ch| {
            if ch.is_ascii_digit() {
                char::from_u32(zero as u32 + (ch as u32 - '0' as u32)).unwrap_or(ch)
            } else {
                ch
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::format_number;
    use crate::compile::DecimalFormat;

    fn default_format() -> DecimalFormat {
        DecimalFormat {
            name: None,
            decimal_separator: '.',
            grouping_separator: ',',
            infinity: "Infinity".to_owned(),
            minus_sign: '-',
            nan: "NaN".to_owned(),
            percent: '%',
            per_mille: '‰',
            zero_digit: '0',
            digit: '#',
            pattern_separator: ';',
        }
    }

    #[test]
    fn formats_grouped_fixed_fraction_and_half_even() {
        let format = default_format();
        assert_eq!(
            format_number(1234.5, "#,##0.00", &format).unwrap(),
            "1,234.50"
        );
        assert_eq!(format_number(2.5, "0", &format).unwrap(), "2");
        assert_eq!(format_number(3.5, "0", &format).unwrap(), "4");
    }

    #[test]
    fn applies_negative_subpattern_and_percent_scaling() {
        let format = default_format();
        assert_eq!(
            format_number(-12.5, "0.0;(0.0)", &format).unwrap(),
            "(12.5)"
        );
        assert_eq!(format_number(0.125, "0%", &format).unwrap(), "12%");
    }
}
