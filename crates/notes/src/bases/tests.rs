use super::*;
use hostdeck_core::ErrorCode;

/// 2024-06-15 12:00 in UTC.
const NOW: u64 = 1_718_452_800_000;
const DAY: u64 = 86_400_000;

fn entry(path: &str, frontmatter: &str) -> Entry {
    let properties = match frontmatter::yaml(frontmatter).unwrap() {
        Value::Map(map) => map,
        _ => BTreeMap::new(),
    };
    Entry {
        item: NoteItemRef::Note { id: path.into() },
        path: path.into(),
        size: 100,
        created_at: NOW - 10 * DAY,
        updated_at: NOW - 3 * DAY,
        tags: Vec::new(),
        links: Vec::new(),
        resolved_links: Vec::new(),
        embeds: Vec::new(),
        backlinks: Vec::new(),
        properties,
    }
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

fn vault() -> Vec<Entry> {
    let mut web = entry(
        "Projects/Web.md",
        "status: Doing\nprice: 10.5\nage: 2\ndue: 2024-07-01\ndone: false\nauthor: '[[Ana]]'\n\
         tasks:\n- '[[Task 1]]'\n- '[[Task 2|two]]'\ntags: [work, web]\nsite: https://x.com/a\n\
         image: '[[cover.png]]'\nraw: [[Ana]]\nx y: spaced\nnested: {a: {b: 7}}\nnums: [3, 1, 2]\n\
         code: A-10\nempty: ''\n",
    );
    web.tags = strings(&["work", "web/front"]);
    web.links = strings(&["Ana", "Task 1", "Missing"]);
    web.resolved_links = strings(&["People/Ana.md", "Tasks/Task 1.md"]);
    web.embeds = strings(&["cover.png"]);
    web.backlinks = strings(&["Tasks/Task 1.md", "Tasks/Task 2.md"]);
    let mut one = entry(
        "Tasks/Task 1.md",
        "hours: 3\nstatus: Done\nproject: '[[Web]]'\nprice: 2",
    );
    one.tags = strings(&["task"]);
    one.resolved_links = strings(&["Projects/Web.md"]);
    let mut two = entry(
        "Tasks/Task 2.md",
        "hours: 4\nstatus: Doing\nproject: '[[Web]]'\nprice: 30",
    );
    two.tags = strings(&["task/small"]);
    two.resolved_links = strings(&["Projects/Web.md"]);
    let ana = entry("People/Ana.md", "born: 1990-02-03\nrole: dev");
    let mut cover = entry("Files/cover.png", "");
    cover.item = NoteItemRef::File { id: "cover".into() };
    vec![web, one, two, ana, cover]
}

fn query(source: &str, view: Option<&str>) -> Result<BaseResult> {
    let vault = vault();
    evaluate(source, view, &vault, vault.get(3), NOW, 0)
}

/// Evaluates an expression on `Projects/Web.md`.
fn value(expr: &str) -> BaseValue {
    let base = format!(
        "filters: file.name == 'Web.md'\nformulas:\n  x: {}\nviews:\n- type: table\n  order: [formula.x]",
        serde_json::to_string(expr).unwrap()
    );
    let mut result = query(&base, None).unwrap();
    result.groups.remove(0).rows.remove(0).values.remove(0)
}

fn show(value: &BaseValue) -> String {
    match value {
        BaseValue::Null => "null".into(),
        BaseValue::Bool(b) => b.to_string(),
        BaseValue::Number(n) => n.to_string(),
        BaseValue::Text(t) => format!("'{t}'"),
        BaseValue::Date(d) => format!("@{d}"),
        BaseValue::Link(l) => l.clone(),
        BaseValue::List(l) => format!("({})", l.iter().map(show).collect::<Vec<_>>().join(" ")),
        BaseValue::Error(e) => format!("error: {e}"),
    }
}

fn check(cases: &[(&str, &str)]) {
    for (expr, expected) in cases {
        assert_eq!(show(&value(expr)), *expected, "{expr}");
    }
}

fn fails(cases: &[&str]) {
    for expr in cases {
        assert!(
            matches!(value(expr), BaseValue::Error(_)),
            "{expr}: {:?}",
            value(expr)
        );
    }
}

fn paths(result: &BaseResult) -> Vec<&str> {
    let rows = result.groups.iter().flat_map(|g| &g.rows);
    rows.map(|r| r.path.as_str()).collect()
}

#[test]
fn literals_and_operators() {
    check(&[
        ("1 + 2 * 3", "7"),
        ("(1 + 2) * 3", "9"),
        ("7 % 4 - 10 / 4", "0.5"),
        ("1 / 0", "'Infinity'"),
        ("'a' + 1 + true", "'a1true'"),
        ("1 + 1 + 'a'", "'2a'"),
        ("-price", "-10.5"),
        ("!done", "true"),
        ("price > 10 && age == 2", "true"),
        ("missing || status", "true"),
        ("'10' == 10", "true"),
        ("'b' > 'a'", "true"),
        ("missing > 1", "false"),
        ("missing < 1", "false"),
        ("missing == null", "true"),
        ("missing != 'x'", "true"),
        ("missing * 2", "null"),
        ("missing + 2", "2"),
        ("[1, [2]] == [1, [2]]", "true"),
        ("[1, 2] == [1, 3]", "false"),
        ("{a: 1} == {'a': 1}", "true"),
        ("[1, 'a', null]", "(1 'a' null)"),
        ("[1, 2][1]", "2"),
        ("[1, 2][5]", "null"),
        ("'héllo'[1]", "'é'"),
    ]);
    fails(&["[1] * 2", "'a' - 1", "1 +", "nope(1)", "-'a'"]);
}

#[test]
fn properties() {
    check(&[
        ("price", "10.5"),
        ("note.price", "10.5"),
        ("Price", "10.5"),
        ("note['x y']", "'spaced'"),
        ("note.nested.a.b", "7"),
        ("nested['a']['b']", "7"),
        ("due", "@2024-07-01"),
        ("author", "[[Ana]]"),
        ("raw", "[[Ana]]"),
        ("tasks", "([[Task 1]] [[Task 2|two]])"),
        ("site", "'https://x.com/a'"),
        ("missing", "null"),
        ("missing.deep.deeper", "null"),
        ("file.name", "'Web.md'"),
        ("file.basename", "'Web'"),
        ("file.path", "'Projects/Web.md'"),
        ("file.folder", "'Projects'"),
        ("file.ext", "'md'"),
        ("file.size", "100"),
        ("file.ctime", "@2024-06-05T12:00:00"),
        ("file.mtime", "@2024-06-12T12:00:00"),
        ("file.tags", "('#work' '#web/front')"),
        ("file.links", "([[Ana]] [[Task 1]] [[Missing]])"),
        ("file.embeds", "([[cover.png]])"),
        ("file.backlinks", "([[Tasks/Task 1]] [[Tasks/Task 2]])"),
        ("file.properties.price", "10.5"),
        ("file.file", "[[Projects/Web|Web]]"),
        ("file", "[[Projects/Web|Web]]"),
        // `this` is Ana.
        ("this.file.name", "'Ana.md'"),
        ("this.role", "'dev'"),
        ("this.note.role", "'dev'"),
        ("this['role']", "'dev'"),
        ("this.folder", "'People'"),
        ("author == this", "true"),
        ("author == this.file", "true"),
        ("author == file", "false"),
        ("raw == author", "true"),
        ("author == 'Ana'", "true"),
        ("author == link('People/Ana')", "true"),
        ("link('nobody') == link('nobody')", "true"),
        ("link('nobody') == link('nothing')", "false"),
    ]);
    fails(&["file.nope", "due.nope"]);
}

#[test]
fn global_functions() {
    check(&[
        (
            "escapeHTML('<a href=\"x\">&')",
            "'&lt;a href=&quot;x&quot;&gt;&amp;'",
        ),
        (
            "date('2024-12-01') + '1M' + '4h' + '3m'",
            "@2025-01-01T04:03:00",
        ),
        ("date('2024-05-01 10:20:30')", "@2024-05-01T10:20:30"),
        ("date(0)", "@1970-01-01T00:00:00"),
        ("date(link('Daily/2024-05-01'))", "@2024-05-01"),
        ("date(missing)", "null"),
        ("now() + (duration('1d') * 2)", "@2024-06-17T12:00:00"),
        ("file(link('[[Ana]]')).path", "'People/Ana.md'"),
        ("file('People/Ana.md').name", "'Ana.md'"),
        ("file('nope')", "null"),
        ("html('<b>')", "'<b>'"),
        ("icon('plus')", "'plus'"),
        ("image(image)", "[[cover.png]]"),
        ("if(price > 1, 'yes', nope.x)", "'yes'"),
        ("if(missing, 1)", "null"),
        ("if('', 1, 2)", "2"),
        ("link('Ana')", "[[Ana]]"),
        ("link('[[Ana|x]]')", "[[Ana|x]]"),
        ("link('Ana', 'show')", "[[Ana|show]]"),
        ("link('https://x.com')", "'https://x.com'"),
        ("link('https://x.com', 'X')", "'[X](https://x.com)'"),
        ("link(file.ctime.date().toString())", "[[2024-06-05]]"),
        ("list('a')", "('a')"),
        ("list([1])", "(1)"),
        ("max(1, 3, 2)", "3"),
        ("min(4, missing, 2)", "2"),
        ("max()", "null"),
        ("now()", "@2024-06-15T12:00:00"),
        ("today()", "@2024-06-15"),
        ("number('3.4')", "3.4"),
        ("number(true)", "1"),
        ("number(now())", "1718452800000"),
        ("random() >= 0 && random() < 1", "true"),
        ("random() == random()", "false"),
    ]);
    fails(&[
        "number('x')",
        "date('x')",
        "duration('x')",
        "max('a')",
        "if(1)",
        "link()",
    ]);
}

#[test]
fn any_and_dates() {
    check(&[
        ("(1).isTruthy()", "true"),
        ("[].isTruthy()", "false"),
        ("'example'.isType('string')", "true"),
        ("true.isType('boolean')", "true"),
        ("due.isType('date')", "true"),
        ("author.isType('link')", "true"),
        ("missing.isType('null')", "true"),
        ("(123).toString()", "'123'"),
        ("[1, 'a'].toString()", "'1, a'"),
        ("due.year + '/' + due.month + '/' + due.day", "'2024/7/1'"),
        (
            "now().hour + now().minute + now().second + now().millisecond",
            "12",
        ),
        ("now().date()", "@2024-06-15"),
        (
            "now().date().format('YYYY-MM-DD HH:mm:ss')",
            "'2024-06-15 00:00:00'",
        ),
        ("now().time()", "'12:00:00'"),
        ("file.mtime.relative()", "'3 days ago'"),
        ("due.isEmpty()", "false"),
        ("file.mtime > now() - '1 week'", "true"),
        ("due < now()", "false"),
        ("due == '2024-07-01'", "true"),
        ("due > '2024-06-30'", "true"),
        ("(due - today()).days", "16"),
        ("due - today()", "'16 days'"),
        ("((now() - file.ctime) / 86400000).round()", "10"),
        ("(now() - file.ctime) / duration('1d')", "10"),
        ("(now() - file.ctime) > '1w'", "true"),
        ("duration('1h') + '30m' == duration('90m')", "true"),
        ("due.startsWith('2024')", "true"),
    ]);
    fails(&["today() + '999999y'", "today() * 2"]);
}

#[test]
fn strings_functions() {
    check(&[
        ("'héllo'.length", "5"),
        ("'hello'.contains('ell')", "true"),
        ("'hello'.containsAll('h', 'x')", "false"),
        ("'hello'.containsAny('x', 'e')", "true"),
        ("'hello'.startsWith('he') && 'hello'.endsWith('lo')", "true"),
        ("''.isEmpty()", "true"),
        ("empty.isEmpty()", "true"),
        ("missing.isEmpty()", "true"),
        ("missing.contains('x')", "false"),
        ("missing.lower()", "null"),
        ("'AÇ'.lower()", "'aç'"),
        ("'a:b:c'.replace(':', '-')", "'a-b-c'"),
        ("'a:b:c'.replace(/:/, '-')", "'a-b:c'"),
        ("'a:b:c'.replace(/:/g, '-')", "'a-b-c'"),
        (
            "'John Smith'.replace(/(\\w+) (\\w+)/, '$2, $1')",
            "'Smith, John'",
        ),
        ("'ab'.replace(/(?<x>a)/, '$<x>$&$$$1a$9')", "'aa$aa$9b'"),
        ("'ab'.replace('', '-')", "'-a-b-'"),
        ("'123'.repeat(2)", "'123123'"),
        ("'hello'.reverse()", "'olleh'"),
        ("'hello'.slice(1, 4)", "'ell'"),
        ("'hello'.slice(-2)", "'lo'"),
        ("'hello'.slice(4, 1)", "''"),
        ("'a,b,c,d'.split(',', 3)", "('a' 'b' 'c')"),
        ("'a1b22c'.split(/\\d+/)", "('a' 'b' 'c')"),
        ("'añb'.split('')", "('a' 'ñ' 'b')"),
        ("'hello wORLD'.title()", "'Hello WORLD'"),
        ("'  hi '.trim()", "'hi'"),
        ("site.contains('x.com')", "true"),
        ("/a.c/i.matches('xABCx')", "true"),
        ("/^\\d+$/.matches(price)", "false"),
    ]);
    fails(&[
        "'a'.repeat(-1)",
        "'a'.repeat(1e9)",
        "'a'.contains()",
        "'a'.round()",
        "'a'.slice('x')",
    ]);
}

#[test]
fn numbers_functions() {
    check(&[
        ("(-5).abs()", "5"),
        ("(2.1).ceil()", "3"),
        ("(2.9).floor()", "2"),
        ("(2.5).round()", "3"),
        ("(2.3333).round(2)", "2.33"),
        ("(3.14159).toFixed(2)", "'3.14'"),
        ("price.toFixed(2)", "'10.50'"),
        ("(5).isEmpty()", "false"),
    ]);
    fails(&["(1).toFixed(-1)", "(1).lower()"]);
}

#[test]
fn list_functions() {
    check(&[
        ("[1,2,3].length", "3"),
        ("[1,2,3].contains(2)", "true"),
        ("[1,2,3].containsAll(2,3)", "true"),
        ("[1,2,3].containsAny(5,4)", "false"),
        ("[1,2,3,4].filter(value > 2)", "(3 4)"),
        ("[5,6,7].filter(index != 1)", "(5 7)"),
        ("[1,[2,[3]]].flat()", "(1 2 (3))"),
        ("[].isEmpty()", "true"),
        ("[1,2,3].join(',')", "'1,2,3'"),
        ("[1,2].map(value + index)", "(1 3)"),
        ("[[1,2],[3]].map(value.map(value * 2))", "((2 4) (6))"),
        ("[1,2,3].reduce(acc + value, 0)", "6"),
        (
            "[4,'x',9,2].filter(value.isType('number')).reduce(if(acc == null || value > acc, value, acc), null)",
            "9",
        ),
        ("[1,2,3].reverse()", "(3 2 1)"),
        ("[1,2,3,4].slice(1,3)", "(2 3)"),
        ("[1,2,3,4].slice(-1)", "(4)"),
        ("nums.sort()", "(1 2 3)"),
        ("['c','a','b10','b9'].sort()", "('a' 'b9' 'b10' 'c')"),
        ("[1,2,2,3,'2'].unique()", "(1 2 3 '2')"),
        ("[author, raw, link('People/Ana')].unique().length", "1"),
        ("[1,2,3,6].mean()", "3"),
        ("[1,2,3,6].median()", "2.5"),
        ("[1,2].sum() + [1,2].min() + [1,2].max()", "6"),
        ("tasks.contains(link('Task 2'))", "true"),
        ("[author].contains(this)", "true"),
        ("author.contains(this)", "true"),
        ("author.contains('An')", "true"),
        (
            "file.tags.contains('work') && file.tags.contains('#work')",
            "true",
        ),
        ("tags.contains('web')", "true"),
        ("missing.map(value).length", "null"),
        // Outside of a list function these are properties.
        ("value", "null"),
    ]);
    fails(&["(1).map(value)", "[1].map()", "[1].lower()"]);
}

#[test]
fn links_files_and_objects() {
    check(&[
        ("author.asFile().properties.role", "'dev'"),
        ("link('nope').asFile()", "null"),
        ("project.asFile().properties.role", "null"),
        (
            "tasks.map(value.asFile().properties.hours).reduce(acc + value, 0)",
            "7",
        ),
        (
            "file.backlinks.map(value.asFile().properties.hours).sum()",
            "7",
        ),
        (
            "tasks.filter(value.asFile().properties.status != 'Done').length",
            "1",
        ),
        ("tasks[0].linksTo(file)", "true"),
        ("author.linksTo(file)", "false"),
        ("file.asLink()", "[[Projects/Web]]"),
        ("file.asLink('w')", "[[Projects/Web|w]]"),
        ("file.hasLink(this.file)", "true"),
        ("file.hasLink('Ana') && file.hasLink('[[Ana]]')", "true"),
        ("file.hasLink('Task 2')", "false"),
        ("file.hasLink('cover.png')", "true"),
        ("file.hasLink('missing')", "true"),
        ("file.hasLink('other')", "false"),
        (
            "file.hasProperty('price') && !file.hasProperty('role')",
            "true",
        ),
        ("file.hasTag('web')", "true"),
        ("file.hasTag('#WORK')", "true"),
        ("file.hasTag('we')", "false"),
        ("file.hasTag('x', 'work')", "true"),
        (
            "file.inFolder('Projects') && file.inFolder('/') && file.inFolder('Projects/')",
            "true",
        ),
        ("file.inFolder('Proj')", "false"),
        ("{'b': 1, a: [2]}.keys()", "('a' 'b')"),
        ("{b: 1, a: 2}.values()", "(2 1)"),
        ("{}.isEmpty()", "true"),
        ("file.properties.isEmpty()", "false"),
        ("file.properties.keys().contains('price')", "true"),
        ("{a: {b: 1}}", "'{a: {b: 1}}'"),
    ]);
}

#[test]
fn time_zone_is_the_local_one() {
    let entries = vec![entry("a.md", "at: 2024-01-01T01:00:00Z\nday: 2024-01-01")];
    let base = "formulas: {n: now(), t: today(), ms: 'number(at)'}\n\
                views: [{type: table, order: [file.mtime, at, day, formula.n, formula.t, formula.ms]}]";
    let late = NOW + DAY / 2 + 3_600_000;
    let result = evaluate(base, None, &entries, None, late, -180).unwrap();
    let cells: Vec<_> = result.groups[0].rows[0].values.iter().map(show).collect();
    assert_eq!(
        cells,
        [
            "@2024-06-12T09:00:00",
            "@2023-12-31T22:00:00",
            "@2024-01-01",
            "@2024-06-15T22:00:00",
            "@2024-06-15",
            "1704070800000",
        ]
    );
}

const COMPLETE: &str = r#"
filters:
  and:
    - file.ext == "md"
    - not:
        - file.inFolder("People")
formulas:
  formatted_price: 'if(price, price.toFixed(2) + " dollars")'
  ppu: "(price / age).toFixed(2)"
  double: formula.total * 2
  total: price + 1
properties:
  status:
    displayName: Status
  formula.formatted_price:
    displayName: "Price"
  file.ext:
    displayName: Extension
summaries:
  customAverage: 'values.mean().round(3)'
views:
  - type: table
    name: "My table"
    limit: 10
    groupBy:
      property: note.status
      direction: DESC
    order:
      - file.name
      - file.ext
      - status
      - formula.formatted_price
      - price
      - formula.double
    sort:
      - property: price
        direction: DESC
    summaries:
      note.price: Average
      formula.double: customAverage
  - type: cards
    name: Covers
    filters: image
    image: note.image
    imageFit: contain
    cardSize: 200
    order: [file.name]
  - type: kanban
    name: Board
    groupBy: status
    groupOrder: [Planned, Done, null]
"#;

#[test]
fn complete_base() {
    let result = query(COMPLETE, None).unwrap();
    assert_eq!(result.warnings, Vec::<String>::new());
    let views: Vec<_> = result
        .views
        .iter()
        .map(|v| (v.name.as_str(), v.kind.as_str()))
        .collect();
    assert_eq!(
        views,
        [
            ("My table", "table"),
            ("Covers", "cards"),
            ("Board", "kanban")
        ]
    );
    assert_eq!(result.total, 3);
    let columns: Vec<_> = result
        .columns
        .iter()
        .map(|c| (c.id.as_str(), c.label.as_str(), c.summary.as_deref()))
        .collect();
    assert_eq!(
        columns,
        [
            ("file.name", "name", None),
            ("file.ext", "Extension", None),
            ("note.status", "Status", None),
            ("formula.formatted_price", "Price", None),
            ("note.price", "price", Some("14.17")),
            ("formula.double", "double", Some("30.333")),
        ]
    );
    let keys: Vec<_> = result
        .groups
        .iter()
        .map(|g| show(g.key.as_ref().unwrap()))
        .collect();
    assert_eq!(keys, ["'Done'", "'Doing'"]);
    assert_eq!(
        paths(&result),
        ["Tasks/Task 1.md", "Tasks/Task 2.md", "Projects/Web.md"]
    );
    let cells: Vec<_> = result.groups[0].rows[0].values.iter().map(show).collect();
    assert_eq!(
        cells,
        ["'Task 1.md'", "'md'", "'Done'", "'2.00 dollars'", "2", "6"]
    );
}

#[test]
fn cards_and_unsupported_views() {
    let result = query(COMPLETE, Some("covers")).unwrap();
    assert_eq!((result.view, result.warnings.len()), (1, 0));
    assert_eq!(paths(&result), ["Projects/Web.md"]);
    assert_eq!(result.groups[0].key, None);
    assert_eq!(
        result.groups[0].rows[0].cover.as_deref(),
        Some("[[cover.png]]")
    );

    let result = query(COMPLETE, Some("Board")).unwrap();
    assert_eq!(
        result.warnings,
        ["views of type `kanban` are not supported"]
    );
    // In the order of the list, with the empty one and without the one left out.
    let groups: Vec<_> = result
        .groups
        .iter()
        .map(|g| (show(g.key.as_ref().unwrap()), g.rows.len()))
        .collect();
    assert_eq!(
        groups,
        [
            ("'Planned'".into(), 0),
            ("'Done'".into(), 1),
            ("null".to_owned(), 0)
        ]
    );
}

#[test]
fn defaults_and_tolerance() {
    let result = query("", None).unwrap();
    assert_eq!(result.views[0].name, "Table");
    assert_eq!(result.columns[0].id, "file.name");
    // By name, ignoring case and with numbers in order.
    assert_eq!(
        paths(&result),
        [
            "People/Ana.md",
            "Files/cover.png",
            "Tasks/Task 1.md",
            "Tasks/Task 2.md",
            "Projects/Web.md"
        ]
    );
    let odd = "foo: 1\nformulas: [x]\nviews:\n- 5\n- {name: V, type: list, order: x, limit: -1, bar: 2, \
               sort: [{direction: ASC}], summaries: {file.name: Nope}}\n";
    let result = query(odd, Some("V")).unwrap();
    assert_eq!(result.view, 1);
    assert_eq!(result.total, 5);
    assert_eq!(result.warnings.len(), 8, "{:?}", result.warnings);
    let result = query("views: [{type: table, name: A}]", Some("B")).unwrap();
    assert_eq!((result.view, result.warnings.len()), (0, 1));
    for bad in ["[1]", "text", "a: ["] {
        assert_eq!(query(bad, None).unwrap_err().code, ErrorCode::InvalidInput);
    }
}

#[test]
fn filters() {
    let found = |filters: &str| {
        let result = query(&format!("filters: {filters}"), None).unwrap();
        result.total
    };
    for (filters, count) in [
        ("file.hasTag('task')", 2),
        (
            "{or: [file.hasTag('work'), {and: [file.hasTag('task'), 'price > 2']}]}",
            2,
        ),
        ("{not: [file.hasTag('task'), file.ext == 'png']}", 2),
        ("{and: []}", 5),
        ("{or: []}", 5),
        ("{not: []}", 5),
        ("{and: file.ext == 'md'}", 4),
        ("[file.ext == 'md', file.hasTag('task')]", 2),
        ("['', null]", 5),
        ("'false'", 0),
        ("false", 0),
        ("file.hasLink(this.file)", 1),
        ("status", 3),
    ] {
        assert_eq!(found(filters), count, "{filters}");
    }
    for bad in [
        "'price >'",
        "{xor: [a]}",
        "'nope(1)'",
        "{and: [{or: ['(']}]}",
    ] {
        let error = query(&format!("filters: {bad}"), None).unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidInput, "{bad}");
    }
    let error = query("filters: 'price >'", None).unwrap_err();
    assert!(error.message.contains("price >"), "{}", error.message);
    // A failure in one file does not hide the others.
    let result = query("filters: price.toFixed(0) == '2'", None).unwrap();
    assert_eq!((result.total, result.warnings.len()), (1, 0));
    let result = query("filters: status.round() == 1", None).unwrap();
    assert_eq!((result.total, result.warnings.len()), (0, 1));
    // Only the filters of the chosen view matter.
    let base = "views: [{type: table, name: A}, {type: table, name: B, filters: '('}]";
    assert!(query(base, None).is_ok() && query(base, Some("B")).is_err());
}

#[test]
fn formulas_that_fail() {
    let base = "formulas: {a: formula.b, b: formula.c + 1, c: formula.a, d: '1 +', e: formula.nope, f: 'price'}\n\
                views: [{type: table, order: [formula.a, formula.b, formula.d, formula.e, formula.f]}]";
    let result = query(base, None).unwrap();
    let cells = &result.groups[0].rows[2].values;
    assert!(matches!(&cells[0], BaseValue::Error(e) if e.contains("circular")));
    assert!(matches!(&cells[1], BaseValue::Error(_)));
    assert!(matches!(&cells[2], BaseValue::Error(_)));
    assert!(matches!(&cells[3], BaseValue::Error(_)));
    assert_eq!(cells[4], BaseValue::Number(2.0));
    assert_eq!(result.warnings.len(), 1, "{:?}", result.warnings);
}

#[test]
fn sorting() {
    let entries: Vec<_> = [
        ("a.md", "v: 10"),
        ("b.md", "v: 9"),
        ("c.md", ""),
        ("d.md", "v: item 10"),
        ("e.md", "v: Item 9"),
        ("f.md", "v: 2024-01-01"),
        ("g.md", "v: 10"),
    ]
    .iter()
    .map(|(path, yaml)| entry(path, yaml))
    .collect();
    let sorted = |sort: &str, limit: &str| {
        let base = format!("views: [{{type: table, sort: [{sort}] {limit}}}]");
        let result = evaluate(&base, None, &entries, None, NOW, 0).unwrap();
        let names: String = paths(&result).iter().map(|p| &p[..1]).collect();
        (names, result.total)
    };
    assert_eq!(sorted("{property: v}", "").0, "bagfedc");
    // Without a value is last here too, and equal ones stay by name.
    assert_eq!(sorted("{property: v, direction: DESC}", "").0, "defagbc");
    let two = "{property: v, direction: DESC}, {property: file.name, direction: DESC}";
    assert_eq!(sorted(two, "").0, "defgabc");
    assert_eq!(sorted("{property: v}", ", limit: 2"), ("ba".into(), 7));
}

#[test]
fn default_summaries() {
    let entries: Vec<_> = [
        "n: 1\nd: 2024-01-01\nb: true\nt: x",
        "n: 2\nd: 2024-01-11\nb: false\nt: x",
        "n: 6\nd: 2024-01-05\nb: true\nt: y",
        "n: text\nt: ''",
    ]
    .iter()
    .enumerate()
    .map(|(i, yaml)| entry(&format!("{i}.md"), yaml))
    .collect();
    for (column, name, expected) in [
        ("n", "Average", "3"),
        ("n", "Min", "1"),
        ("n", "Max", "6"),
        ("n", "Sum", "9"),
        ("n", "Range", "5"),
        ("n", "Median", "2"),
        ("n", "Stddev", "2.16"),
        ("d", "Earliest", "2024-01-01"),
        ("d", "Latest", "2024-01-11"),
        ("d", "Range", "10 days"),
        ("b", "Checked", "2"),
        ("b", "Unchecked", "1"),
        ("d", "Empty", "1"),
        ("t", "Empty", "1"),
        ("t", "Filled", "3"),
        ("t", "Unique", "2"),
        ("t", "Sum", ""),
        ("n", "count", "4"),
        ("t", "joined", "x, x, y, "),
    ] {
        let base = format!(
            "summaries: {{count: values.length, joined: \"values.join(', ')\"}}\n\
             views: [{{type: table, order: [{column}], summaries: {{{column}: {name}}}}}]"
        );
        let result = evaluate(&base, None, &entries, None, NOW, 0).unwrap();
        assert_eq!(
            result.columns[0].summary.as_deref(),
            Some(expected),
            "{column} {name}"
        );
    }
}

#[test]
fn ambiguous_links() {
    let mut a = entry("x/a.md", "to: '[[n]]'\nrel: '[[../y/n]]'\npart: '[[y/n]]'");
    let entries = |a: Entry| {
        vec![
            entry("deep/er/n.md", ""),
            entry("x/n.md", ""),
            entry("y/n.md", ""),
            a,
        ]
    };
    let base = "filters: file.name == 'a.md'\nformulas: {a: to.asFile().path, b: rel.asFile().path, c: part.asFile().path}\n\
                views: [{type: table, order: [formula.a, formula.b, formula.c]}]";
    let cells = |entries: &[Entry]| {
        let result = evaluate(base, None, entries, None, NOW, 0).unwrap();
        result.groups[0].rows[0]
            .values
            .iter()
            .map(show)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        cells(&entries(a.clone())),
        ["'x/n.md'", "'y/n.md'", "'y/n.md'"]
    );
    a.resolved_links = strings(&["deep/er/n.md"]);
    assert_eq!(cells(&entries(a))[0], "'deep/er/n.md'");
}

#[test]
fn context_outside_the_entries() {
    let entries = vault();
    let mut base = entry("Bases/All.base", "");
    base.links = strings(&["x"]);
    let source = "formulas: {a: this.file.folder, b: file.hasLink(this.file), c: this.x}\n\
                  views: [{type: table, order: [formula.a, formula.b, formula.c]}]";
    for (context, expected) in [(Some(&base), "'Bases'"), (None, "null")] {
        let result = evaluate(source, None, &entries, context, NOW, 0).unwrap();
        let cells: Vec<_> = result.groups[0].rows[0].values.iter().map(show).collect();
        assert_eq!(cells, [expected, "false", "null"]);
    }
}

#[test]
fn hostile_expressions_end() {
    let started = std::time::Instant::now();
    let many = "'x'.repeat(2000).split('')";
    fails(&[
        "[1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25].reduce(acc + acc, 'xx')",
        &format!("{many}.map({many}.map({many}.length))"),
        &format!("{many}.reduce([acc], 1)"),
        &format!("{many}.reduce([acc, acc], 1)"),
        &format!("{many}.reduce(link(acc.toString() + 'aaaaaaaaaaaaaaaaa'.repeat(99999)), 1)"),
        "'a'.repeat(1000000).replace(/a/g, 'b'.repeat(1000000))",
        "'a'.repeat(1000000).split('').map('a'.repeat(1000000))",
    ]);
    // A long chain of formulas, each one deep.
    let mut base = String::from("formulas:\n  f0: '1'\n");
    for i in 1..400 {
        let inner = format!("{}formula.f{}{}", "(1 + ".repeat(40), i - 1, ")".repeat(40));
        base.push_str(&format!("  f{i}: '{inner}'\n"));
    }
    base.push_str("views: [{type: table, order: [formula.f399, formula.f2]}]");
    let result = query(&base, None).unwrap();
    let cells = &result.groups[0].rows[0].values;
    assert!(matches!(cells[0], BaseValue::Error(_)));
    assert_eq!(cells[1], BaseValue::Number(81.0));

    let slow = format!("filters: \"{many}.map({many}.length).length\"");
    let entries: Vec<_> = (0..200).map(|i| entry(&format!("{i}.md"), "")).collect();
    let error = evaluate(&slow, None, &entries, None, NOW, 0).unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidInput);
    assert!(started.elapsed().as_secs() < 60, "{:?}", started.elapsed());
}

#[test]
fn the_result_has_a_limit() {
    let entries: Vec<_> = (0..200).map(|i| entry(&format!("{i}.md"), "")).collect();
    let base = "formulas: {a: \"'x'.repeat(1000000)\"}\nviews: [{type: table, order: [formula.a]}]";
    let result = evaluate(base, None, &entries, None, NOW, 0).unwrap();
    let rows = &result.groups[0].rows;
    assert!(matches!(rows[0].values[0], BaseValue::Text(_)));
    assert!(matches!(rows[199].values[0], BaseValue::Error(_)));
}

#[test]
fn odd_expressions_never_panic() {
    let pieces = [
        "1",
        "'é'",
        "price",
        "file",
        "this",
        "note",
        "formula.x",
        "+",
        "-",
        "*",
        "/",
        "%",
        "==",
        "<",
        "&&",
        "!",
        "(",
        ")",
        "[",
        "]",
        "{",
        "}",
        ",",
        ".",
        ":",
        ".slice(-1)",
        ".length",
        ".toString()",
        ".map(value)",
        ".format('[')",
        "now()",
        "duration('1M')",
        "/a/",
        "null",
        "tasks",
        ".sort()",
        ".toFixed(2)",
        ".split('')",
        ".properties",
        ".relative()",
        "[0]",
    ];
    let mut seed = 7u64;
    for _ in 0..150 {
        let mut base = String::from("formulas:\n");
        for f in 0..50 {
            let mut source = String::new();
            for _ in 0..6 {
                seed = seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                source.push_str(pieces[(seed >> 33) as usize % pieces.len()]);
            }
            base.push_str(&format!(
                "  f{f}: {}\n",
                serde_json::to_string(&source).unwrap()
            ));
        }
        let columns: Vec<_> = (0..50).map(|f| format!("formula.f{f}")).collect();
        base.push_str(&format!(
            "views: [{{type: table, order: [{}]}}]",
            columns.join(", ")
        ));
        query(&base, None).unwrap();
    }
}

/// `cargo test -p hostdeck-notes --release bases -- --ignored --nocapture`
#[test]
#[ignore = "benchmark"]
fn benchmark() {
    let entries: Vec<_> = (0..10_000)
        .map(|i| {
            let yaml = format!(
                "status: {}\nprice: {}\nage: {}\ndue: 2024-{:02}-10\nproject: '[[Note {}]]'\nlist: [a, b, c]",
                ["Doing", "Done", "Planned"][i % 3],
                i % 97,
                i % 7 + 1,
                i % 12 + 1,
                i / 10,
            );
            let mut e = entry(&format!("Folder {}/Note {i}.md", i % 50), &yaml);
            e.tags = strings(&["task", "a/b"]);
            e.links = vec![format!("Note {}", i / 10)];
            e.resolved_links = vec![format!("Folder {}/Note {}.md", i / 10 % 50, i / 10)];
            e
        })
        .collect();
    let plain = "views: [{type: table, order: [file.name, status, price]}]";
    let full = "filters: {and: [file.hasTag('task'), 'price > 5']}\n\
                formulas: {ppu: '(price / age).toFixed(2)', late: 'if(due < now(), \"late\", \"\")', \
                up: project.asFile().properties.price}\n\
                views: [{type: table, order: [file.name, status, price, due, formula.ppu, formula.late, formula.up], \
                sort: [{property: status}, {property: due, direction: DESC}], groupBy: status, \
                summaries: {price: Average, formula.up: Unique}}]";
    for (name, base) in [("plain", plain), ("full", full)] {
        let started = std::time::Instant::now();
        let result = evaluate(base, None, &entries, None, NOW, 0).unwrap();
        println!("{name}: {} rows in {:?}", result.total, started.elapsed());
        assert!(result.warnings.is_empty());
    }
}
