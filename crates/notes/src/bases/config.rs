//! What the YAML of a base says. What is not understood becomes a warning.
use super::Column;
use super::eval::Formula;
use super::expr::{self, Expr};
use super::warn;
use crate::frontmatter::Value;
use portopus_core::{Error, Result};
use std::collections::BTreeMap;

const MAX_FORMULAS: usize = 500;
const MAX_COLUMNS: usize = 200;
const MAX_TESTS: usize = 500;
type Map = BTreeMap<String, Value>;

/// Kinds the interface can draw.
const KINDS: [&str; 3] = ["table", "cards", "list"];
const KEYS: [&str; 5] = ["filters", "formulas", "properties", "summaries", "views"];
const VIEW_KEYS: [&str; 19] = [
    "type",
    "name",
    "filters",
    "order",
    "sort",
    "limit",
    "groupBy",
    "groupOrder",
    "summaries",
    "image",
    // Only change how it is drawn.
    "imageFit",
    "imageAspectRatio",
    "cardSize",
    "rowHeight",
    "columnSize",
    "markers",
    "indentProperties",
    "nestedProperties",
    "separator",
];

pub enum Filter {
    All(Vec<Filter>),
    Any(Vec<Filter>),
    None(Vec<Filter>),
    Test(Expr),
}

pub struct Order {
    pub column: Column,
    pub descending: bool,
}

pub struct View {
    /// The one of the base and the one of the view.
    pub filter: Filter,
    pub columns: Vec<Column>,
    pub sort: Vec<Order>,
    pub limit: Option<usize>,
    pub group: Option<Order>,
    /// Groups to show, in this order.
    pub groups: Option<Vec<Value>>,
    pub summaries: Vec<(Column, String)>,
    pub image: Option<Column>,
}

pub struct Base {
    root: Map,
    /// Name and kind.
    pub views: Vec<(String, String)>,
}

impl Column {
    /// Without a prefix it is a property of the note.
    pub fn parse(id: &str) -> Self {
        let id = id.trim();
        match id.split_once('.') {
            Some(("note", name)) => Self::Note(name.to_owned()),
            Some(("file", name)) => Self::File(name.to_owned()),
            Some(("formula", name)) => Self::Formula(name.to_owned()),
            _ => Self::Note(id.to_owned()),
        }
    }
    pub fn id(&self) -> String {
        match self {
            Self::Note(name) => format!("note.{name}"),
            Self::File(name) => format!("file.{name}"),
            Self::Formula(name) => format!("formula.{name}"),
        }
    }
    pub fn name(&self) -> &str {
        match self {
            Self::Note(name) | Self::File(name) | Self::Formula(name) => name,
        }
    }
}

fn text(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::Text(t) => Some(t.trim().to_owned()).filter(|t| !t.is_empty()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Null | Value::List(_) | Value::Map(_) => None,
    }
}

/// An empty map when it is missing, with a warning when it is something else.
fn section<'a>(root: &'a Map, key: &str, warnings: &mut Vec<String>) -> Option<&'a Map> {
    match root.get(key) {
        None | Some(Value::Null) => None,
        Some(Value::Map(map)) => Some(map),
        Some(_) => {
            warn(warnings, format!("`{key}` is not valid"));
            None
        }
    }
}

fn items<'a>(map: &'a Map, key: &str, warnings: &mut Vec<String>) -> &'a [Value] {
    match map.get(key) {
        None | Some(Value::Null) => &[],
        Some(Value::List(items)) => items,
        Some(_) => {
            warn(warnings, format!("`{key}` is not a list"));
            &[]
        }
    }
}

/// `property` with a `direction`, or just the property.
fn order(value: &Value) -> Option<Order> {
    let (column, direction) = match value {
        Value::Map(map) => {
            let column = text(map.get("property").or_else(|| map.get("column")))?;
            (column, text(map.get("direction")))
        }
        other => (text(Some(other))?, None),
    };
    Some(Order {
        column: Column::parse(&column),
        descending: direction.is_some_and(|d| d.eq_ignore_ascii_case("desc")),
    })
}

fn filter(value: Option<&Value>, tests: &mut usize) -> Result<Filter> {
    let nested = |value: &Value, tests: &mut usize| match value {
        Value::List(items) => {
            let items = items.iter().filter(|v| !blank(v));
            items.map(|v| filter(Some(v), tests)).collect()
        }
        other if blank(other) => Ok(Vec::new()),
        other => Ok(vec![filter(Some(other), tests)?]),
    };
    match value {
        None | Some(Value::Null) => Ok(Filter::All(Vec::new())),
        Some(list @ Value::List(_)) => Ok(Filter::All(nested(list, tests)?)),
        Some(Value::Map(map)) => {
            let mut parts = Vec::new();
            for (key, value) in map {
                let inner = nested(value, tests)?;
                parts.push(match key.as_str() {
                    "and" => Filter::All(inner),
                    // A group with nothing does not filter.
                    "or" if inner.is_empty() => Filter::All(inner),
                    "or" => Filter::Any(inner),
                    "not" => Filter::None(inner),
                    // Skipping it would show more than what was asked for.
                    _ => {
                        let message = format!("unknown filter group `{key}`: use and, or, not");
                        return Err(Error::invalid(message));
                    }
                });
            }
            Ok(Filter::All(parts))
        }
        Some(scalar) => {
            let Some(source) = text(Some(scalar)) else {
                return Ok(Filter::All(Vec::new()));
            };
            *tests += 1;
            if *tests > MAX_TESTS {
                return Err(Error::invalid("the base has too many filters"));
            }
            let parsed = expr::parse(&source);
            let parsed =
                parsed.map_err(|e| Error::invalid(format!("invalid filter `{source}`: {e}")))?;
            Ok(Filter::Test(parsed))
        }
    }
}

fn blank(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Text(t) => t.trim().is_empty(),
        _ => false,
    }
}

impl Base {
    pub fn new(root: Value, warnings: &mut Vec<String>) -> Result<Self> {
        let root = match root {
            Value::Map(root) => root,
            Value::Null => Map::new(),
            _ => return Err(Error::invalid("the text is not a base")),
        };
        for key in root.keys().filter(|k| !KEYS.contains(&k.as_str())) {
            warn(warnings, format!("unknown key `{key}`"));
        }
        let mut views = Vec::new();
        for (i, view) in items(&root, "views", warnings).iter().enumerate() {
            let map = match view {
                Value::Map(map) => Some(map),
                _ => {
                    warn(warnings, format!("view {} is not valid", i + 1));
                    None
                }
            };
            let field = |key: &str| text(map.and_then(|m| m.get(key)));
            views.push((
                field("name").unwrap_or_else(|| format!("View {}", i + 1)),
                field("type").unwrap_or_else(|| "table".into()),
            ));
        }
        if views.is_empty() {
            views.push(("Table".into(), "table".into()));
        }
        Ok(Self { root, views })
    }

    /// Position of the view with this name; the first one without a name or when there is none.
    pub fn find(&self, name: Option<&str>, warnings: &mut Vec<String>) -> usize {
        let Some(name) = name else {
            return 0;
        };
        let exact = self.views.iter().position(|(n, _)| n == name);
        let close = || {
            let name = name.to_lowercase();
            self.views
                .iter()
                .position(|(n, _)| n.to_lowercase() == name)
        };
        exact.or_else(close).unwrap_or_else(|| {
            warn(warnings, format!("there is no view `{name}`"));
            0
        })
    }

    pub fn formulas(&self, warnings: &mut Vec<String>) -> Vec<Formula> {
        let mut formulas = Vec::new();
        for (name, source) in section(&self.root, "formulas", warnings)
            .into_iter()
            .flatten()
        {
            match text(Some(source)) {
                _ if formulas.len() >= MAX_FORMULAS => {
                    warn(warnings, "the base has too many formulas".into());
                    break;
                }
                Some(source) => formulas.push(Formula::new(name.clone(), source)),
                // Just created in the editor.
                None if blank(source) => formulas.push(Formula::new(name.clone(), "null".into())),
                None => warn(warnings, format!("formula `{name}` is not valid")),
            }
        }
        formulas
    }

    /// Expression of a summary defined in the base.
    pub fn summary(&self, name: &str) -> Option<String> {
        match self.root.get("summaries") {
            Some(Value::Map(map)) => text(map.get(name)),
            _ => None,
        }
    }

    pub fn label(&self, column: &Column) -> String {
        let shown = |id: &str| match self.root.get("properties") {
            Some(Value::Map(all)) => match all.get(id) {
                Some(Value::Map(one)) => text(one.get("displayName")),
                _ => None,
            },
            _ => None,
        };
        let bare = || match column {
            Column::Note(name) => shown(name),
            _ => None,
        };
        let label = shown(&column.id()).or_else(bare);
        label.unwrap_or_else(|| column.name().to_owned())
    }

    pub fn view(&self, at: usize, warnings: &mut Vec<String>) -> Result<View> {
        let empty = Map::new();
        let map = match self.root.get("views") {
            Some(Value::List(views)) => match views.get(at) {
                Some(Value::Map(map)) => map,
                _ => &empty,
            },
            _ => &empty,
        };
        let kind = self.views.get(at).map_or("table", |(_, kind)| kind);
        if KINDS.contains(&kind) {
            for key in map.keys().filter(|k| !VIEW_KEYS.contains(&k.as_str())) {
                warn(warnings, format!("unknown key `{key}` in the view"));
            }
        } else {
            warn(
                warnings,
                format!("views of type `{kind}` are not supported"),
            );
        }
        let _ = section(&self.root, "properties", warnings);
        let _ = section(&self.root, "summaries", warnings);

        let mut tests = 0;
        let filter = Filter::All(vec![
            filter(self.root.get("filters"), &mut tests)?,
            filter(map.get("filters"), &mut tests)?,
        ]);
        let mut columns: Vec<Column> = Vec::new();
        for id in items(map, "order", warnings)
            .iter()
            .filter_map(|v| text(Some(v)))
        {
            let column = Column::parse(&id);
            if columns.len() >= MAX_COLUMNS {
                warn(warnings, "the view has too many columns".into());
                break;
            }
            if !columns.contains(&column) {
                columns.push(column);
            }
        }
        if columns.is_empty() {
            columns.push(Column::File("name".into()));
        }
        let mut sort = Vec::new();
        for item in items(map, "sort", warnings).iter().take(20) {
            match order(item) {
                Some(order) => sort.push(order),
                None => warn(warnings, "an item of `sort` is not valid".into()),
            }
        }
        let limit = match map.get("limit") {
            None | Some(Value::Null) => None,
            Some(Value::Number(n)) if *n >= 0.0 => Some(*n as usize).filter(|n| *n > 0),
            Some(_) => {
                warn(warnings, "`limit` is not valid".into());
                None
            }
        };
        let group = map.get("groupBy").filter(|v| !blank(v)).and_then(|value| {
            let group = order(value);
            if group.is_none() {
                warn(warnings, "`groupBy` is not valid".into());
            }
            group
        });
        let groups = matches!(map.get("groupOrder"), Some(Value::List(_)))
            .then(|| items(map, "groupOrder", warnings).to_vec());
        let mut summaries = Vec::new();
        for (id, name) in section(map, "summaries", warnings).into_iter().flatten() {
            if let Some(name) = text(Some(name)) {
                summaries.push((Column::parse(id), name));
            }
        }
        Ok(View {
            filter,
            columns,
            sort,
            limit,
            group,
            groups,
            summaries,
            image: text(map.get("image")).map(|id| Column::parse(&id)),
        })
    }
}
