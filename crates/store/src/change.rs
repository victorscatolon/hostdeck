//! Registro com relógio por campo e a função de merge.
//!
//! O estado é um CRDT: para cada campo vale o maior instante e, para o registro, o maior
//! tombstone. Por isso a ordem e a repetição das entregas não importam.
//!
//! `seen` (o que o autor já tinha incorporado ao escrever) não influi no resultado; só separa uma
//! edição concorrente, cuja versão perdedora merece ser guardada, de uma atualização comum.
use hostdeck_core::{Error, ErrorCode, Hlc, Result};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::sync::Arc;
use zeroize::Zeroize;

/// Vetor de versões: dispositivo -> (ms, contador) do último instante incorporado.
pub type Seen = BTreeMap<String, (u64, u32)>;

const SECRET_KIND: &str = "secret";
/// Maior inteiro exato em `number` do JavaScript; instantes acima disso são dados inválidos.
const MAX_MS: u64 = (1 << 53) - 1;

fn covers(seen: &Seen, at: &Hlc) -> bool {
    seen.get(&at.device)
        .is_some_and(|last| *last >= (at.ms, at.counter))
}

#[derive(Clone, PartialEq)]
pub struct Cell {
    pub value: Value,
    pub at: Hlc,
    pub seen: Arc<Seen>,
}

impl std::fmt::Debug for Cell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cell").field("at", &self.at).finish()
    }
}

impl Drop for Cell {
    fn drop(&mut self) {
        wipe(&mut self.value);
    }
}

impl Cell {
    fn cmp_rank(&self, other: &Self) -> Ordering {
        // Instantes iguais com conteúdo diferente só ocorrem com identidade de dispositivo
        // duplicada; ainda assim o desempate precisa ser igual em todo lugar.
        self.at
            .cmp(&other.at)
            .then_with(|| self.value.to_string().cmp(&other.value.to_string()))
            .then_with(|| self.seen.cmp(&other.seen))
    }
    pub(crate) fn has_seen(&self, at: &Hlc) -> bool {
        covers(&self.seen, at)
    }
}

/// Apaga os textos contidos no valor.
pub(crate) fn wipe(value: &mut Value) {
    match value {
        Value::String(s) => s.zeroize(),
        Value::Array(items) => items.iter_mut().for_each(wipe),
        Value::Object(map) => map.values_mut().for_each(wipe),
        _ => {}
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Tombstone {
    pub at: Hlc,
    pub seen: Arc<Seen>,
}

/// Estado (total ou parcial) de um registro. É a unidade gravada no banco e trocada pelo sync.
///
/// `kind` é texto para que tipos criados por versões mais novas atravessem esta sem se perder.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub kind: String,
    pub id: String,
    pub fields: BTreeMap<String, Cell>,
    pub deleted: Option<Tombstone>,
}

/// Versão perdedora de uma edição concorrente.
#[derive(Debug, Clone)]
pub struct Lost {
    pub field: String,
    pub cell: Cell,
}

impl Change {
    pub fn new(kind: impl Into<String>, id: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            id: id.into(),
            fields: BTreeMap::new(),
            deleted: None,
        }
    }

    /// Um campo mais novo que o tombstone recria o registro por inteiro: os campos antigos são
    /// mantidos sob o tombstone, senão uma edição concorrente ressuscitaria um host sem endereço.
    pub fn is_alive(&self) -> bool {
        self.fields
            .values()
            .any(|c| self.deleted.as_ref().is_none_or(|d| c.at > d.at))
    }

    /// Todos os instantes contidos.
    pub fn instants(&self) -> impl Iterator<Item = &Hlc> {
        self.fields
            .values()
            .map(|c| &c.at)
            .chain(self.deleted.iter().map(|d| &d.at))
    }

    /// Campos visíveis, sem o `id`.
    pub(crate) fn view(&self) -> Option<Map<String, Value>> {
        self.is_alive().then(|| {
            self.fields
                .iter()
                .map(|(k, c)| (k.clone(), c.value.clone()))
                .collect()
        })
    }

    /// Incorpora `other` (mesmo kind e id) e devolve as versões que perderam sem que o vencedor
    /// as conhecesse.
    pub fn merge(&mut self, other: Change) -> Vec<Lost> {
        let mut lost = Vec::new();
        for (field, incoming) in other.fields {
            let Some(current) = self.fields.get_mut(&field) else {
                self.fields.insert(field, incoming);
                continue;
            };
            let loser = match incoming.cmp_rank(current) {
                Ordering::Equal => continue,
                Ordering::Greater => std::mem::replace(current, incoming),
                Ordering::Less => incoming,
            };
            if loser.value != current.value && !current.has_seen(&loser.at) {
                lost.push(Lost { field, cell: loser });
            }
        }
        self.deleted = self.deleted.take().max(other.deleted);
        if let Some(d) = &self.deleted {
            if !self.is_alive() {
                // Edições que o autor da exclusão não conhecia.
                lost.extend(
                    self.fields
                        .iter()
                        .filter(|(_, c)| !covers(&d.seen, &c.at))
                        .map(|(f, c)| Lost {
                            field: f.clone(),
                            cell: c.clone(),
                        }),
                );
            }
            // Segredo excluído não fica guardado: tem um campo só, então nada seria restaurado
            // pela metade.
            if self.kind == SECRET_KIND {
                self.fields.retain(|_, c| c.at > d.at);
            }
        }
        lost
    }
}

#[derive(Serialize)]
struct CellOut<'a> {
    v: &'a Value,
    at: &'a Hlc,
    s: usize,
}
#[derive(Serialize)]
struct ChangeOut<'a> {
    kind: &'a str,
    id: &'a str,
    /// Vetores distintos usados abaixo, por índice.
    seen: Vec<&'a Seen>,
    fields: BTreeMap<&'a str, CellOut<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    deleted: Option<(&'a Hlc, usize)>,
}
#[derive(Deserialize)]
struct CellIn {
    v: Value,
    at: Hlc,
    s: usize,
}
#[derive(Deserialize)]
struct ChangeIn {
    kind: String,
    id: String,
    seen: Vec<Arc<Seen>>,
    fields: BTreeMap<String, CellIn>,
    #[serde(default)]
    deleted: Option<(Hlc, usize)>,
}

impl Serialize for Change {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        fn index<'a>(all: &mut Vec<&'a Seen>, seen: &'a Seen) -> usize {
            all.iter().position(|x| *x == seen).unwrap_or_else(|| {
                all.push(seen);
                all.len() - 1
            })
        }
        let mut seen = Vec::new();
        let fields = self
            .fields
            .iter()
            .map(|(k, c)| {
                let s = index(&mut seen, &c.seen);
                (
                    k.as_str(),
                    CellOut {
                        v: &c.value,
                        at: &c.at,
                        s,
                    },
                )
            })
            .collect();
        let deleted = self
            .deleted
            .as_ref()
            .map(|d| (&d.at, index(&mut seen, &d.seen)));
        ChangeOut {
            kind: &self.kind,
            id: &self.id,
            seen,
            fields,
            deleted,
        }
        .serialize(s)
    }
}

impl<'de> Deserialize<'de> for Change {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error as _;
        let raw = ChangeIn::deserialize(d)?;
        let seen = |i: usize| {
            raw.seen
                .get(i)
                .cloned()
                .ok_or_else(|| D::Error::custom("bad version vector index"))
        };
        let mut fields = BTreeMap::new();
        for (k, c) in raw.fields {
            let cell = Cell {
                value: c.v,
                at: c.at,
                seen: seen(c.s)?,
            };
            fields.insert(k, cell);
        }
        let deleted = match raw.deleted {
            Some((at, i)) => Some(Tombstone { at, seen: seen(i)? }),
            None => None,
        };
        let change = Change {
            kind: raw.kind,
            id: raw.id,
            fields,
            deleted,
        };
        if change.instants().any(|at| at.ms > MAX_MS) {
            return Err(D::Error::custom("instant out of range"));
        }
        Ok(change)
    }
}

/// Reaplica a edição `new` sobre o valor cru `raw`, mantendo em objetos aninhados as chaves que
/// esta versão não conhece: as que estão em `raw` mas não em `known` (o que ela conseguiu ler).
pub(crate) fn overlay(raw: Option<&Value>, known: Option<&Value>, new: Value) -> Value {
    match (raw, known, new) {
        (Some(Value::Object(raw)), Some(Value::Object(known)), Value::Object(new)) => {
            let mut out: Map<String, Value> = new
                .into_iter()
                .map(|(k, v)| {
                    let merged = overlay(raw.get(&k), known.get(&k), v);
                    (k, merged)
                })
                .collect();
            for (k, v) in raw {
                if !known.contains_key(k) && !out.contains_key(k) {
                    out.insert(k.clone(), v.clone());
                }
            }
            Value::Object(out)
        }
        (_, _, new) => new,
    }
}

/// Lê `T` ignorando só os campos que esta versão não entende (por exemplo, uma variante nova de
/// enum), para que o registro continue visível. Eles seguem intactos no banco.
pub(crate) fn decode_lenient<T: serde::de::DeserializeOwned>(
    map: &Map<String, Value>,
) -> Result<T> {
    if let Ok(v) = serde_json::from_value(Value::Object(map.clone())) {
        return Ok(v);
    }
    let readable: Map<String, Value> = map
        .iter()
        .filter(|(k, v)| {
            let single = Map::from_iter([((*k).clone(), (*v).clone())]);
            serde_json::from_value::<T>(Value::Object(single)).is_ok()
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    serde_json::from_value(Value::Object(readable)).map_err(|_| {
        Error::new(
            ErrorCode::Corrupted,
            "record cannot be read by this version",
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use serde_json::json;

    fn hlc(device: &str, ms: u64) -> Hlc {
        Hlc {
            ms,
            counter: 0,
            device: device.into(),
        }
    }
    fn seen(items: &[(&str, u64)]) -> Arc<Seen> {
        Arc::new(
            items
                .iter()
                .map(|(d, ms)| ((*d).into(), (*ms, 0)))
                .collect(),
        )
    }
    fn edit(field: &str, value: &str, at: Hlc, s: Arc<Seen>) -> Change {
        let mut c = Change::new("host", "1");
        c.fields.insert(
            field.into(),
            Cell {
                value: json!(value),
                at,
                seen: s,
            },
        );
        c
    }
    fn delete(at: Hlc, s: Arc<Seen>) -> Change {
        let mut c = Change::new("host", "1");
        c.deleted = Some(Tombstone { at, seen: s });
        c
    }

    #[test]
    fn sequential_update_is_not_a_conflict_in_any_order() {
        let a = edit("name", "a", hlc("A", 1), seen(&[("A", 1)]));
        let b = edit("name", "b", hlc("B", 2), seen(&[("A", 1), ("B", 2)]));
        let mut x = a.clone();
        assert!(x.merge(b.clone()).is_empty());
        let mut y = b;
        assert!(y.merge(a).is_empty());
        assert_eq!(x, y);
        assert_eq!(x.fields["name"].value, json!("b"));
    }

    #[test]
    fn concurrent_edit_reports_the_loser_in_any_order() {
        let a = edit("name", "a", hlc("A", 1), seen(&[("A", 1)]));
        let b = edit("name", "b", hlc("B", 2), seen(&[("B", 2)]));
        let mut x = a.clone();
        let mut y = b.clone();
        for lost in [x.merge(b.clone()), y.merge(a.clone())] {
            assert_eq!(lost.len(), 1);
            assert_eq!(lost[0].cell.value, json!("a"));
        }
        assert!(x.merge(b).is_empty());
        // Mesmo valor dos dois lados não interessa a ninguém.
        let same = edit("name", "b", hlc("C", 1), seen(&[]));
        assert!(x.merge(same).is_empty());
    }

    #[test]
    fn newer_edit_revives_the_whole_record() {
        let mut r = edit("address", "10.0.0.1", hlc("A", 1), seen(&[("A", 1)]));
        r.merge(delete(hlc("A", 5), seen(&[("A", 5)])));
        assert!(!r.is_alive());
        r.merge(edit("name", "x", hlc("B", 6), seen(&[("A", 1), ("B", 6)])));
        let view = r.view().unwrap();
        assert_eq!(view["address"], json!("10.0.0.1"));
        assert_eq!(view["name"], json!("x"));
    }

    #[test]
    fn deletion_reports_only_edits_its_author_had_not_seen() {
        let mut r = edit("address", "ip", hlc("A", 1), seen(&[("A", 1)]));
        r.merge(edit("name", "x", hlc("B", 3), seen(&[("A", 1), ("B", 3)])));
        let lost = r.merge(delete(hlc("A", 5), seen(&[("A", 5)])));
        assert_eq!(lost.len(), 1);
        assert_eq!(lost[0].field, "name");
    }

    #[test]
    fn deleted_secret_drops_its_value() {
        let mut s = edit("value", "pw", hlc("A", 1), seen(&[]));
        s.kind = "secret".into();
        let mut d = delete(hlc("A", 2), seen(&[("A", 2)]));
        d.kind = "secret".into();
        s.merge(d);
        assert!(s.fields.is_empty() && !s.is_alive());
    }

    #[test]
    fn json_round_trip_and_range_check() {
        let mut c = edit("name", "x", hlc("B", 3), seen(&[("A", 1), ("B", 3)]));
        c.merge(edit("address", "y", hlc("A", 1), seen(&[("A", 1)])));
        c.merge(delete(hlc("A", 2), seen(&[("A", 2)])));
        let text = serde_json::to_string(&c).unwrap();
        assert_eq!(serde_json::from_str::<Change>(&text).unwrap(), c);
        let far = serde_json::to_string(&edit("n", "v", hlc("A", u64::MAX), seen(&[]))).unwrap();
        assert!(serde_json::from_str::<Change>(&far).is_err());
        assert!(!format!("{:?}", c.fields).contains('y'));
    }

    #[test]
    fn overlay_keeps_unknown_nested_keys_only() {
        let raw = json!({"methods": ["agent"], "future": 1, "keyPath": "a"});
        let known = json!({"methods": ["agent"], "keyPath": "a"});
        let new = json!({"methods": [], "keyPath": null});
        assert_eq!(
            overlay(Some(&raw), Some(&known), new),
            json!({"methods": [], "keyPath": null, "future": 1})
        );
        // Chave conhecida que saiu do valor novo foi removida de propósito.
        let raw = json!({"a": 1, "b": 2});
        assert_eq!(
            overlay(Some(&raw), Some(&raw), json!({"a": 1})),
            json!({"a": 1})
        );
    }

    fn arb_change() -> impl Strategy<Value = Change> {
        let cell = (0u64..6, 0u8..3, 0u8..3, prop::collection::vec(0u64..6, 3)).prop_map(
            |(ms, dev, value, known)| {
                let devices = ["A", "B", "C"];
                Cell {
                    value: json!(value),
                    at: hlc(devices[dev as usize], ms),
                    seen: Arc::new(
                        devices
                            .iter()
                            .zip(known)
                            .map(|(d, ms)| ((*d).into(), (ms, 0)))
                            .collect(),
                    ),
                }
            },
        );
        (
            prop::bool::ANY,
            prop::collection::btree_map("[ab]", cell.clone(), 0..3),
            prop::option::weighted(0.3, cell),
        )
            .prop_map(|(secret, fields, tomb)| {
                let mut c = Change::new(if secret { "secret" } else { "host" }, "1");
                c.fields = fields;
                c.deleted = tomb.map(|t| Tombstone {
                    at: t.at.clone(),
                    seen: t.seen.clone(),
                });
                // Um tombstone já vem normalizado, como sai de `merge`.
                let mut out = Change::new(c.kind.clone(), "1");
                out.merge(c);
                out
            })
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(2000))]

        #[test]
        fn merge_converges_for_any_order_and_repetition(
            changes in prop::collection::vec(arb_change(), 1..8),
            order in prop::collection::vec(any::<prop::sample::Index>(), 0..16),
        ) {
            let fold = |items: Vec<Change>| {
                // Um registro por tipo: a mistura de segredo e host testa os dois ramos.
                let mut hosts = Change::new("host", "1");
                let mut secrets = Change::new("secret", "1");
                for c in items {
                    if c.kind == "secret" { secrets.merge(c); } else { hosts.merge(c); }
                }
                (hosts, secrets)
            };
            let expected = fold(changes.clone());
            let mut shuffled: Vec<Change> =
                order.iter().map(|i| i.get(&changes).clone()).collect();
            shuffled.extend(changes.iter().rev().cloned());
            prop_assert_eq!(fold(shuffled), expected);
        }

        #[test]
        fn merge_is_associative(a in arb_change(), b in arb_change(), c in arb_change()) {
            let (mut b, mut c) = (b, c);
            b.kind = a.kind.clone();
            c.kind = a.kind.clone();
            let mut left = a.clone();
            left.merge(b.clone());
            left.merge(c.clone());
            let mut bc = b;
            bc.merge(c);
            let mut right = a;
            right.merge(bc);
            prop_assert_eq!(left, right);
        }
    }
}
