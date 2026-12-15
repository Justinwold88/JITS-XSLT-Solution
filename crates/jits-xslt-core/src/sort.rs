//! Stable multi-key sorting helpers for XSLT 1.0 §10.

use std::cmp::Ordering;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SortDataType {
    Text,
    Number,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SortOrder {
    Ascending,
    Descending,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CaseOrder {
    UpperFirst,
    LowerFirst,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SortValue {
    Text(String),
    Number(f64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SortSettings {
    pub(crate) data_type: SortDataType,
    pub(crate) order: SortOrder,
    pub(crate) case_order: Option<CaseOrder>,
}

pub(crate) fn compare_keys(
    left: &[SortValue],
    right: &[SortValue],
    settings: &[SortSettings],
) -> Ordering {
    for ((left, right), setting) in left.iter().zip(right).zip(settings) {
        let ordering = match (left, right, setting.data_type) {
            (SortValue::Number(left), SortValue::Number(right), SortDataType::Number) => {
                compare_numbers(*left, *right)
            }
            (SortValue::Text(left), SortValue::Text(right), SortDataType::Text) => {
                compare_text(left, right, setting.case_order)
            }
            _ => Ordering::Equal,
        };
        let ordering = match setting.order {
            SortOrder::Ascending => ordering,
            SortOrder::Descending => ordering.reverse(),
        };
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    Ordering::Equal
}

fn compare_numbers(left: f64, right: f64) -> Ordering {
    match (left.is_nan(), right.is_nan()) {
        (true, true) => Ordering::Equal,
        // XSLT 1.0 §10 places NaN before all numbers in ascending order.
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (false, false) => left.partial_cmp(&right).unwrap_or(Ordering::Equal),
    }
}

fn compare_text(left: &str, right: &str, case_order: Option<CaseOrder>) -> Ordering {
    let folded_left = left.to_lowercase();
    let folded_right = right.to_lowercase();
    let primary = folded_left.cmp(&folded_right);
    if primary != Ordering::Equal || case_order.is_none() {
        return primary;
    }

    for (left, right) in left.chars().zip(right.chars()) {
        if left == right || left.to_lowercase().to_string() != right.to_lowercase().to_string() {
            continue;
        }
        let uppercase_first = case_order == Some(CaseOrder::UpperFirst);
        match (left.is_uppercase(), right.is_uppercase()) {
            (true, false) => {
                return if uppercase_first {
                    Ordering::Less
                } else {
                    Ordering::Greater
                }
            }
            (false, true) => {
                return if uppercase_first {
                    Ordering::Greater
                } else {
                    Ordering::Less
                }
            }
            _ => {}
        }
    }
    Ordering::Equal
}

#[cfg(test)]
mod tests {
    use super::{compare_keys, CaseOrder, SortDataType, SortOrder, SortSettings, SortValue};
    use std::cmp::Ordering;

    #[test]
    fn nan_is_first_ascending_and_last_descending() {
        let ascending = [SortSettings {
            data_type: SortDataType::Number,
            order: SortOrder::Ascending,
            case_order: None,
        }];
        let descending = [SortSettings {
            order: SortOrder::Descending,
            ..ascending[0]
        }];
        let nan = [SortValue::Number(f64::NAN)];
        let number = [SortValue::Number(1.0)];
        assert_eq!(compare_keys(&nan, &number, &ascending), Ordering::Less);
        assert_eq!(compare_keys(&nan, &number, &descending), Ordering::Greater);
    }

    #[test]
    fn case_order_breaks_case_only_ties() {
        let upper = [SortSettings {
            data_type: SortDataType::Text,
            order: SortOrder::Ascending,
            case_order: Some(CaseOrder::UpperFirst),
        }];
        assert_eq!(
            compare_keys(
                &[SortValue::Text("A".to_owned())],
                &[SortValue::Text("a".to_owned())],
                &upper,
            ),
            Ordering::Less
        );
    }
}
