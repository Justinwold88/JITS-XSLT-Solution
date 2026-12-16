//! XSLT 1.0 `xsl:number` token formatting.

/// Whether an `xsl:number` `value` must be written as `string(value)`
/// instead of being formatted. XSLT 1.0 section 7.7 (erratum E24) makes NaN,
/// an infinity, or a number below 0.5 an error from which the processor may
/// recover by converting the number with the `string` function. This
/// engine recovers, so negative numbers and zero print as themselves and no
/// format token, padding or grouping applies.
pub(crate) fn needs_string_recovery(value: f64) -> bool {
    !value.is_finite() || value < 0.5
}

pub(crate) fn format_numbers(
    values: &[f64],
    format: &str,
    grouping_separator: Option<char>,
    grouping_size: Option<usize>,
) -> String {
    if values.is_empty() {
        return String::new();
    }
    let (prefix, tokens, separators, suffix) = tokenize_format(format);
    let tokens = if tokens.is_empty() {
        vec!["1".to_owned()]
    } else {
        tokens
    };
    let mut output = prefix;
    for (index, value) in values.iter().enumerate() {
        if index > 0 {
            let separator = separators
                .get(index - 1)
                .or_else(|| separators.last())
                .map(String::as_str)
                .unwrap_or(".");
            output.push_str(separator);
        }
        let token = &tokens[index.min(tokens.len() - 1)];
        output.push_str(&format_one(
            *value,
            token,
            grouping_separator,
            grouping_size,
        ));
    }
    output.push_str(&suffix);
    output
}

fn tokenize_format(format: &str) -> (String, Vec<String>, Vec<String>, String) {
    let mut ranges = Vec::new();
    let mut start = None;
    for (offset, character) in format.char_indices() {
        if character.is_alphanumeric() {
            start.get_or_insert(offset);
        } else if let Some(begin) = start.take() {
            ranges.push((begin, offset));
        }
    }
    if let Some(begin) = start {
        ranges.push((begin, format.len()));
    }
    if ranges.is_empty() {
        return (
            String::new(),
            vec!["1".to_owned()],
            Vec::new(),
            String::new(),
        );
    }
    let tokens = ranges
        .iter()
        .map(|(start, end)| format[*start..*end].to_owned())
        .collect::<Vec<_>>();
    let prefix = format[..ranges[0].0].to_owned();
    let suffix = format[ranges[ranges.len() - 1].1..].to_owned();
    let separators = ranges
        .windows(2)
        .map(|pair| format[pair[0].1..pair[1].0].to_owned())
        .collect();
    (prefix, tokens, separators, suffix)
}

fn format_one(
    value: f64,
    token: &str,
    grouping_separator: Option<char>,
    grouping_size: Option<usize>,
) -> String {
    if !value.is_finite() {
        return if value.is_nan() {
            "NaN".to_owned()
        } else if value.is_sign_negative() {
            "-Infinity".to_owned()
        } else {
            "Infinity".to_owned()
        };
    }
    let negative = value.is_sign_negative() && value != 0.0;
    let number = value.abs().floor() as u64;
    let formatted = match token {
        "a" => alphabetic(number, false).unwrap_or_else(|| number.to_string()),
        "A" => alphabetic(number, true).unwrap_or_else(|| number.to_string()),
        "i" => roman(number)
            .map(|value| value.to_lowercase())
            .unwrap_or_else(|| number.to_string()),
        "I" => roman(number)
            .map(|value| value.to_uppercase())
            .unwrap_or_else(|| number.to_string()),
        _ => {
            let min_width = if token.starts_with('0') {
                token.chars().count().max(1)
            } else {
                1
            };
            let mut result = format!("{number:0width$}", width = min_width);
            if let (Some(separator), Some(size)) = (grouping_separator, grouping_size) {
                result = group(&result, separator, size);
            }
            result
        }
    };
    if negative {
        format!("-{formatted}")
    } else {
        formatted
    }
}

fn alphabetic(mut number: u64, uppercase: bool) -> Option<String> {
    if number == 0 {
        return None;
    }
    let base = if uppercase { b'A' } else { b'a' };
    let mut result = Vec::new();
    while number > 0 {
        number -= 1;
        result.push((base + (number % 26) as u8) as char);
        number /= 26;
    }
    result.reverse();
    Some(result.into_iter().collect())
}

fn roman(mut number: u64) -> Option<String> {
    if !(1..=3999).contains(&number) {
        return None;
    }
    let mut output = String::new();
    for (value, digits) in [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ] {
        while number >= value {
            output.push_str(digits);
            number -= value;
        }
    }
    Some(output)
}

fn group(source: &str, separator: char, size: usize) -> String {
    if size == 0 || source.len() <= size {
        return source.to_owned();
    }
    let mut output = String::with_capacity(source.len() + source.len() / size);
    for (index, character) in source.chars().enumerate() {
        if index > 0 && (source.len() - index) % size == 0 {
            output.push(separator);
        }
        output.push(character);
    }
    output
}

#[cfg(test)]
mod tests {
    use super::format_numbers;

    #[test]
    fn formats_padded_alphabetic_roman_and_literals() {
        assert_eq!(format_numbers(&[3.0], "01", None, None), "03");
        assert_eq!(format_numbers(&[27.0], "a", None, None), "aa");
        assert_eq!(format_numbers(&[14.0], "I", None, None), "XIV");
        assert_eq!(format_numbers(&[2.0, 4.0], "1.1.", None, None), "2.4.");
    }

    #[test]
    fn groups_decimal_numbers() {
        assert_eq!(
            format_numbers(&[12345.0], "1", Some(','), Some(3)),
            "12,345"
        );
    }
}
