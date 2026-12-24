//! Default summaries of a column.
use super::date::Duration;
use super::eval::Evaluator;
use super::value::{Eval, Val, number_text, round};
use std::collections::HashSet;

pub fn mean(numbers: &[f64]) -> Option<f64> {
    (!numbers.is_empty()).then(|| numbers.iter().sum::<f64>() / numbers.len() as f64)
}

pub fn median(mut numbers: Vec<f64>) -> Option<f64> {
    numbers.sort_by(f64::total_cmp);
    let half = numbers.len() / 2;
    let upper = *numbers.get(half)?;
    if numbers.len() % 2 == 1 {
        return Some(upper);
    }
    Some((numbers.get(half.checked_sub(1)?)? + upper) / 2.0)
}

/// Of the whole population.
pub fn stddev(numbers: &[f64]) -> Option<f64> {
    let mean = mean(numbers)?;
    let squares: f64 = numbers.iter().map(|n| (n - mean).powi(2)).sum();
    Some((squares / numbers.len() as f64).sqrt())
}

/// `None` when there is no default summary with this name.
pub fn default(evaluator: &Evaluator<'_>, name: &str, values: &[Val]) -> Eval<Option<String>> {
    let numbers = || -> Vec<f64> {
        let numbers = values.iter().filter_map(|v| match v {
            Val::Number(n) if !n.is_nan() => Some(*n),
            _ => None,
        });
        numbers.collect()
    };
    let dates = || {
        values.iter().filter_map(|v| match v {
            Val::Date(d) => Some(*d),
            _ => None,
        })
    };
    let count = |test: &dyn Fn(&Val) -> bool| {
        let count = values.iter().filter(|v| test(v)).count();
        Some(count.to_string())
    };
    // Rounded, so that 0.1 + 0.2 does not show its noise.
    let number = |n: Option<f64>, digits: f64| n.map(|n| number_text(round(n, digits)));
    let least = |n: Vec<f64>| n.into_iter().reduce(f64::min);
    let most = |n: Vec<f64>| n.into_iter().reduce(f64::max);
    let shown = match name.to_ascii_lowercase().as_str() {
        "average" => number(mean(&numbers()), 2.0),
        "median" => number(median(numbers()), 2.0),
        "stddev" => number(stddev(&numbers()), 2.0),
        "sum" => number(
            (!numbers().is_empty()).then(|| numbers().iter().sum()),
            10.0,
        ),
        "min" => number(least(numbers()), 10.0),
        "max" => number(most(numbers()), 10.0),
        "range" => match least(numbers()).zip(most(numbers())) {
            Some((a, b)) => number(Some(b - a), 10.0),
            None => dates()
                .min()
                .zip(dates().max())
                .map(|(a, b)| Duration::from_ms((b.ms - a.ms) as f64).text()),
        },
        "earliest" => dates()
            .min()
            .map(|d| evaluator.shown(&Val::Date(d)))
            .transpose()?,
        "latest" => dates()
            .max()
            .map(|d| evaluator.shown(&Val::Date(d)))
            .transpose()?,
        "checked" => count(&|v| matches!(v, Val::Bool(true))),
        "unchecked" => count(&|v| matches!(v, Val::Bool(false))),
        "empty" => count(&Val::is_empty),
        "filled" => count(&|v| !v.is_empty()),
        "unique" => {
            let mut seen = HashSet::new();
            for value in values.iter().filter(|v| !v.is_empty()) {
                seen.insert(evaluator.key(value)?);
            }
            Some(seen.len().to_string())
        }
        _ => return Ok(None),
    };
    // Nothing to summarise is not the same as an unknown summary.
    Ok(Some(shown.unwrap_or_default()))
}
