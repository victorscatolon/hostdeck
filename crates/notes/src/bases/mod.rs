//! Obsidian Bases: a YAML file with filters, formulas and views over the properties of the notes.
mod config;
mod date;
mod eval;
mod expr;
mod summary;
#[cfg(test)]
mod tests;
mod value;

use crate::frontmatter::{self, Value};
use config::{Base, Filter, View};
use eval::{Evaluator, Scope, SortKey};
use hostdeck_core::notes::{
    BaseColumn, BaseGroup, BaseResult, BaseRow, BaseValue, BaseViewInfo, NoteItemRef,
};
use hostdeck_core::{Error, Result};
use std::collections::{BTreeMap, HashMap};
use value::{Fail, Val};

const MAX_WARNINGS: usize = 50;

/// What the evaluation knows about a note or attachment.
#[derive(Debug, Clone)]
pub struct Entry {
    pub item: NoteItemRef,
    /// With `/` and extension, such as `Projects/web.md`.
    pub path: String,
    pub size: u64,
    /// Milliseconds since 1970.
    pub created_at: u64,
    pub updated_at: u64,
    /// Without `#`, from the text and from the properties.
    pub tags: Vec<String>,
    /// Targets as written, without alias or subpath.
    pub links: Vec<String>,
    /// Paths (with extension) that `links` resolve to.
    pub resolved_links: Vec<String>,
    pub embeds: Vec<String>,
    /// Paths of the notes that link here.
    pub backlinks: Vec<String>,
    pub properties: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq)]
enum Column {
    Note(String),
    File(String),
    Formula(String),
}

/// Once each, and not without end.
fn warn(warnings: &mut Vec<String>, message: String) {
    if warnings.len() < MAX_WARNINGS && !warnings.contains(&message) {
        warnings.push(message);
    }
}

/// Evaluates one view (`None` is the first). `context` is the note where the base is embedded, or
/// the base itself. `now` is in milliseconds and `offset_minutes` is the local time zone.
///
/// A cell that fails has its own error; only a base that cannot be read, a filter that cannot be
/// parsed or too much work fail as a whole. The messages may quote the base: never log them.
pub fn evaluate(
    source: &str,
    view: Option<&str>,
    entries: &[Entry],
    context: Option<&Entry>,
    now: u64,
    offset_minutes: i32,
) -> Result<BaseResult> {
    let root = frontmatter::yaml(source).map_err(Error::invalid)?;
    let mut warnings = Vec::new();
    let base = Base::new(root, &mut warnings)?;
    let at = base.find(view, &mut warnings);
    let view = base.view(at, &mut warnings)?;
    let formulas = base.formulas(&mut warnings);
    let evaluator = Evaluator::new(entries, context, formulas, now, offset_minutes);

    let mut rows = select(&evaluator, &view, entries.len(), &mut warnings)?;
    let total = rows.len();
    sort(&evaluator, &view, entries, &mut rows, &mut warnings);
    rows.truncate(view.limit.unwrap_or(usize::MAX));
    let groups = group(&evaluator, &view, rows, &mut warnings);

    // The values are kept only for the columns with a summary.
    let mut kept: Vec<Option<Vec<Val>>> = Vec::new();
    for column in &view.columns {
        let used = view.summaries.iter().any(|(c, _)| c == column);
        kept.push(used.then(Vec::new));
    }
    let mut shown = Vec::with_capacity(groups.len());
    for (key, rows) in groups {
        let rows = rows.into_iter().filter_map(|i| Some((i, entries.get(i)?)));
        let rows = rows.map(|(i, entry)| BaseRow {
            item: entry.item.clone(),
            path: entry.path.clone(),
            values: cells(&evaluator, &view, i, &mut kept),
            cover: view.image.as_ref().and_then(|image| {
                let value = evaluator.column(image, i).ok()?;
                evaluator.cover(&value)
            }),
        });
        shown.push(BaseGroup {
            key,
            rows: rows.collect(),
        });
    }
    let mut columns = Vec::with_capacity(view.columns.len());
    for (column, values) in view.columns.iter().zip(kept) {
        let summary = values.and_then(|values| {
            let (_, name) = view.summaries.iter().find(|(c, _)| c == column)?;
            let result = summarize(&evaluator, &base, name, values);
            let failed = |e: Fail| warn(&mut warnings, format!("summary `{name}`: {e}"));
            result.map_err(failed).ok()
        });
        columns.push(BaseColumn {
            id: column.id(),
            label: base.label(column),
            summary,
        });
    }
    for (name, error) in evaluator.broken_formulas() {
        warn(&mut warnings, format!("formula `{name}`: {error}"));
    }
    let views = base.views.into_iter();
    Ok(BaseResult {
        views: views
            .map(|(name, kind)| BaseViewInfo { name, kind })
            .collect(),
        view: at as u32,
        columns,
        groups: shown,
        total: total as u32,
        warnings,
    })
}

/// Rows that pass the filters.
fn select(
    evaluator: &Evaluator<'_>,
    view: &View,
    count: usize,
    warnings: &mut Vec<String>,
) -> Result<Vec<usize>> {
    let mut rows = Vec::new();
    let mut failed: Option<(Fail, usize)> = None;
    for row in 0..count {
        let mut error = None;
        if passes(evaluator, &view.filter, row, &mut error) {
            rows.push(row);
        }
        if evaluator.exhausted() {
            return Err(Error::invalid("the filters of the base take too long"));
        }
        if let Some(error) = error {
            failed = Some(match failed {
                Some((first, count)) => (first, count + 1),
                None => (error, 1),
            });
        }
    }
    if let Some((error, count)) = failed {
        warn(
            warnings,
            format!("a filter failed in {count} files: {error}"),
        );
    }
    Ok(rows)
}

/// A test that fails is false.
fn passes(
    evaluator: &Evaluator<'_>,
    filter: &Filter,
    row: usize,
    error: &mut Option<Fail>,
) -> bool {
    match filter {
        Filter::All(inner) => inner.iter().all(|f| passes(evaluator, f, row, error)),
        Filter::Any(inner) => inner.iter().any(|f| passes(evaluator, f, row, error)),
        Filter::None(inner) => !inner.iter().any(|f| passes(evaluator, f, row, error)),
        Filter::Test(expr) => match evaluator.test(expr, row) {
            Ok(passed) => passed,
            Err(e) => {
                error.get_or_insert(e);
                false
            }
        },
    }
}

/// By the properties of the view and then by name.
fn sort(
    evaluator: &Evaluator<'_>,
    view: &View,
    entries: &[Entry],
    rows: &mut Vec<usize>,
    warnings: &mut Vec<String>,
) {
    let path = |row: usize| entries.get(row).map_or("", |e| e.path.as_str());
    let name = |row: usize| path(row).rsplit('/').next().unwrap_or_default();
    let mut keyed: Vec<(Vec<SortKey>, usize)> = Vec::with_capacity(rows.len());
    for row in rows.drain(..) {
        let keys = view.sort.iter().map(|order| {
            let value = evaluator.column(&order.column, row);
            let key = value.and_then(|v| evaluator.sort_key(&v));
            key.unwrap_or_else(|e| {
                warn(
                    warnings,
                    format!("cannot sort by `{}`: {e}", order.column.id()),
                );
                SortKey::Empty
            })
        });
        keyed.push((keys.collect(), row));
    }
    keyed.sort_by(|(a, x), (b, y)| {
        let orders = a.iter().zip(b).zip(&view.sort);
        let mut orders = orders.map(|((a, b), by)| a.order(b, by.descending));
        orders.find(|o| o.is_ne()).unwrap_or_else(|| {
            let names = value::natural(name(*x), name(*y));
            names.then_with(|| path(*x).cmp(path(*y)))
        })
    });
    rows.extend(keyed.into_iter().map(|(_, row)| row));
}

type Group = (Option<BaseValue>, Vec<usize>);

fn group(
    evaluator: &Evaluator<'_>,
    view: &View,
    rows: Vec<usize>,
    warnings: &mut Vec<String>,
) -> Vec<Group> {
    let Some(by) = &view.group else {
        return vec![(None, rows)];
    };
    struct Found {
        key: String,
        order: SortKey,
        value: BaseValue,
        rows: Vec<usize>,
    }
    let read = |value: Val| -> value::Eval<Found> {
        // Empty text and an empty list go with what has no value.
        let value = if value.is_empty() { Val::Null } else { value };
        let key = evaluator.key(&value)?;
        evaluator.reserve(key.len())?;
        Ok(Found {
            key,
            order: evaluator.sort_key(&value)?,
            value: evaluator.output(&value)?,
            rows: Vec::new(),
        })
    };
    let mut groups: Vec<Found> = Vec::new();
    let mut known: HashMap<String, usize> = HashMap::new();
    let mut add = |found: Found, row: Option<usize>| {
        let at = *known.entry(found.key.clone()).or_insert(groups.len());
        if at == groups.len() {
            groups.push(found);
        }
        if let Some(group) = groups.get_mut(at) {
            group.rows.extend(row);
        }
    };
    // The listed ones are shown even without rows.
    let listed = view.groups.as_deref().unwrap_or_default();
    for value in listed {
        if let Ok(found) = evaluator.constant(value).and_then(read) {
            add(found, None);
        }
    }
    for row in rows {
        let found = evaluator.column(&by.column, row).and_then(read);
        let found = found.or_else(|e| {
            warn(
                warnings,
                format!("cannot group by `{}`: {e}", by.column.id()),
            );
            read(Val::Null)
        });
        if let Ok(found) = found {
            add(found, Some(row));
        }
    }
    if view.groups.is_some() {
        let wanted: Vec<_> = listed
            .iter()
            .filter_map(|v| evaluator.constant(v).and_then(read).ok())
            .map(|f| f.key)
            .collect();
        groups.retain(|g| wanted.contains(&g.key));
    } else {
        groups.sort_by(|a, b| a.order.order(&b.order, by.descending));
    }
    groups
        .into_iter()
        .map(|g| (Some(g.value), g.rows))
        .collect()
}

fn cells(
    evaluator: &Evaluator<'_>,
    view: &View,
    row: usize,
    kept: &mut [Option<Vec<Val>>],
) -> Vec<BaseValue> {
    let mut cells = Vec::with_capacity(view.columns.len());
    for (column, kept) in view.columns.iter().zip(kept) {
        let value = evaluator.column(column, row);
        let shown = value.and_then(|value| {
            let shown = evaluator.output(&value)?;
            if let Some(kept) = kept {
                kept.push(value);
            }
            Ok(shown)
        });
        cells.push(shown.unwrap_or_else(|e| BaseValue::Error(e.to_string())));
    }
    cells
}

/// A summary of the base hides the default one with the same name.
fn summarize(
    evaluator: &Evaluator<'_>,
    base: &Base,
    name: &str,
    values: Vec<Val>,
) -> value::Eval<String> {
    evaluator.restart();
    let Some(source) = base.summary(name) else {
        let summary = summary::default(evaluator, name, &values)?;
        return summary.ok_or_else(|| Fail::Message("it does not exist".into()));
    };
    let expr = expr::parse(&source).map_err(Fail::Message)?;
    let scope = Scope {
        values: Some(Val::list(values)?),
        ..Scope::default()
    };
    let value = evaluator.run(&expr, None, &scope)?;
    evaluator.shown(&value)
}
