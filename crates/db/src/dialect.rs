//! Identifiers, literals and type classes of each dialect.
use crate::lexer::Flavor;
use hostdeck_core::model::DbDriver;
use hostdeck_core::{Error, Result};

/// What matters about a type to build a literal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Class {
    Integer,
    Decimal,
    Float,
    Bit,
    Binary,
    Text,
    Json,
    /// SQLite without affinity: each cell has its own type.
    Untyped,
}

pub(crate) fn quote_ident(name: &str, driver: DbDriver) -> String {
    match driver {
        DbDriver::Mysql => format!("`{}`", name.replace('`', "``")),
        DbDriver::Postgres | DbDriver::Sqlite => format!("\"{}\"", name.replace('"', "\"\"")),
    }
}

pub(crate) fn qualified(schema: Option<&str>, name: &str, driver: DbDriver) -> String {
    match schema {
        Some(s) if !s.is_empty() => {
            format!("{}.{}", quote_ident(s, driver), quote_ident(name, driver))
        }
        _ => quote_ident(name, driver),
    }
}

pub(crate) fn quote_text(value: &str, flavor: Flavor) -> String {
    if flavor.driver == DbDriver::Sqlite && value.contains('\0') {
        // SQLite ends the SQL at the first NUL.
        return format!("CAST(X'{}' AS TEXT)", &hex(value.as_bytes())[2..]);
    }
    let quoted = value.replace('\'', "''");
    if !value.contains('\\') {
        return format!("'{quoted}'");
    }
    match flavor.driver {
        DbDriver::Mysql if flavor.backslash => format!("'{}'", quoted.replace('\\', "\\\\")),
        // E'...' works with any standard_conforming_strings.
        DbDriver::Postgres => format!("E'{}'", quoted.replace('\\', "\\\\")),
        _ => format!("'{quoted}'"),
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(2 + bytes.len() * 2);
    out.push_str("0x");
    for b in bytes {
        out.push(DIGITS[usize::from(b >> 4)] as char);
        out.push(DIGITS[usize::from(b & 15)] as char);
    }
    out
}

/// Digits of a well-formed `0x...` value.
fn hex_digits(value: &str) -> Option<&str> {
    let d = value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))?;
    (d.len() % 2 == 0 && d.bytes().all(|b| b.is_ascii_hexdigit())).then_some(d)
}

pub(crate) fn is_integer(v: &str) -> bool {
    let d = v.strip_prefix(['-', '+']).unwrap_or(v);
    !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())
}

pub(crate) fn is_number(v: &str) -> bool {
    let v = v.strip_prefix(['-', '+']).unwrap_or(v);
    let (mantissa, exponent) = match v.split_once(['e', 'E']) {
        Some((m, e)) => (m, Some(e)),
        None => (v, None),
    };
    let (int, frac) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    !(int.is_empty() && frac.is_empty())
        && digits(int)
        && digits(frac)
        && exponent.is_none_or(is_integer)
}

/// SQL literal of a cell given as text. Refuses values the server would silently convert.
pub(crate) fn literal(
    value: Option<&str>,
    class: Class,
    column: &str,
    flavor: Flavor,
) -> Result<String> {
    let Some(v) = value else {
        return Ok("NULL".into());
    };
    let bad = |what: &str| {
        Err(Error::invalid(format!(
            "column \"{column}\": value is not a valid {what}"
        )))
    };
    match flavor.driver {
        DbDriver::Postgres => {
            // Untyped literal: the server reads it with the precision of the column's type.
            if v.contains('\0') {
                return bad("PostgreSQL text (contains a NUL character)");
            }
            if class == Class::Binary {
                return match hex_digits(v) {
                    Some(d) => Ok(format!("E'\\\\x{d}'")),
                    None => bad("binary value (expected 0x followed by hexadecimal digits)"),
                };
            }
            Ok(quote_text(v, flavor))
        }
        DbDriver::Mysql => match class {
            Class::Integer => match v.to_ascii_lowercase().as_str() {
                "true" => Ok("1".into()),
                "false" => Ok("0".into()),
                _ if is_integer(v) => Ok(v.to_owned()),
                _ => bad("integer"),
            },
            Class::Decimal | Class::Float if is_number(v) => Ok(v.to_owned()),
            Class::Decimal | Class::Float => bad("number"),
            Class::Bit if !v.is_empty() && v.bytes().all(|b| matches!(b, b'0' | b'1')) => {
                Ok(format!("b'{v}'"))
            }
            Class::Bit => bad("bit value (expected only 0 and 1)"),
            Class::Binary => match hex_digits(v) {
                Some(d) => Ok(format!("X'{d}'")),
                None => bad("binary value (expected 0x followed by hexadecimal digits)"),
            },
            Class::Text | Class::Json | Class::Untyped => Ok(quote_text(v, flavor)),
        },
        DbDriver::Sqlite => {
            let numeric = |v: &str| {
                if is_integer(v) {
                    // Outside i64, SQLite would store an approximate REAL.
                    return v.parse::<i64>().ok().map(|_| v.to_owned());
                }
                is_number(v).then(|| v.to_owned())
            };
            match class {
                Class::Integer | Class::Decimal | Class::Float => match v {
                    "Inf" => Ok("9e999".into()),
                    "-Inf" => Ok("-9e999".into()),
                    _ if is_integer(v) && numeric(v).is_none() => bad("64-bit integer"),
                    _ => Ok(numeric(v).unwrap_or_else(|| quote_text(v, flavor))),
                },
                Class::Binary | Class::Untyped => {
                    if let Some(d) = hex_digits(v) {
                        return Ok(format!("X'{d}'"));
                    }
                    // Only the canonical form: "007" is text.
                    match v.parse::<i64>() {
                        Ok(n) if n.to_string() == v => Ok(v.to_owned()),
                        _ => Ok(quote_text(v, flavor)),
                    }
                }
                _ => Ok(quote_text(v, flavor)),
            }
        }
    }
}

/// Class from the declared type name.
pub(crate) fn class_of(type_name: &str, driver: DbDriver) -> Class {
    let t = type_name.to_ascii_uppercase();
    let base = t.split(['(', ' ']).next().unwrap_or("");
    match driver {
        DbDriver::Mysql => match base {
            "TINYINT" | "SMALLINT" | "MEDIUMINT" | "INT" | "INTEGER" | "BIGINT" | "YEAR"
            | "BOOLEAN" | "SERIAL" => Class::Integer,
            "DECIMAL" | "NUMERIC" => Class::Decimal,
            "FLOAT" | "DOUBLE" | "REAL" => Class::Float,
            "BIT" => Class::Bit,
            "JSON" => Class::Json,
            "BINARY" | "VARBINARY" | "BLOB" | "TINYBLOB" | "MEDIUMBLOB" | "LONGBLOB"
            | "GEOMETRY" | "POINT" | "LINESTRING" | "POLYGON" | "MULTIPOINT"
            | "MULTILINESTRING" | "MULTIPOLYGON" | "GEOMETRYCOLLECTION" | "GEOMCOLLECTION"
            | "VECTOR" => Class::Binary,
            _ => Class::Text,
        },
        DbDriver::Postgres => {
            if t.ends_with("[]") {
                return Class::Text;
            }
            match base {
                "SMALLINT" | "INTEGER" | "BIGINT" | "INT2" | "INT4" | "INT8" | "OID" => {
                    Class::Integer
                }
                "NUMERIC" => Class::Decimal,
                "REAL" | "DOUBLE" | "FLOAT4" | "FLOAT8" => Class::Float,
                "BYTEA" => Class::Binary,
                "BIT" | "VARBIT" => Class::Bit,
                "JSON" | "JSONB" => Class::Json,
                _ => Class::Text,
            }
        }
        // Affinity rules: https://sqlite.org/datatype3.html#determination_of_column_affinity
        DbDriver::Sqlite => {
            let has = |s: &str| t.contains(s);
            if has("INT") {
                Class::Integer
            } else if has("CHAR") || has("CLOB") || has("TEXT") {
                Class::Text
            } else if t.is_empty() {
                Class::Untyped
            } else if has("BLOB") {
                Class::Binary
            } else if has("REAL") || has("FLOA") || has("DOUB") {
                Class::Float
            } else {
                Class::Decimal
            }
        }
    }
}

/// Shortest text that converts back to the same value, in the style of the servers.
pub(crate) fn float_text(plain: String, scientific: String, magnitude: f64) -> String {
    if magnitude == 0.0 || (1e-5..1e15).contains(&magnitude) {
        plain
    } else {
        scientific
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lit(d: DbDriver, c: Class, v: &str) -> Result<String> {
        literal(Some(v), c, "c", Flavor::new(d))
    }

    #[test]
    fn identifiers() {
        assert_eq!(quote_ident("a`b", DbDriver::Mysql), "`a``b`");
        assert_eq!(
            qualified(Some("s"), "a\"b", DbDriver::Postgres),
            "\"s\".\"a\"\"b\""
        );
        assert_eq!(qualified(None, "t", DbDriver::Sqlite), "\"t\"");
    }

    #[test]
    fn text_escapes_per_dialect() {
        let v = r"it's \ ok";
        assert_eq!(
            quote_text(v, Flavor::new(DbDriver::Mysql)),
            r"'it''s \\ ok'"
        );
        assert_eq!(
            quote_text(v, Flavor::new(DbDriver::Postgres)),
            r"E'it''s \\ ok'"
        );
        assert_eq!(
            quote_text(v, Flavor::new(DbDriver::Sqlite)),
            r"'it''s \ ok'"
        );
        let strict = Flavor {
            backslash: false,
            ..Flavor::new(DbDriver::Mysql)
        };
        assert_eq!(quote_text(v, strict), r"'it''s \ ok'");
    }

    #[test]
    fn numbers_stay_exact_or_fail() -> Result<()> {
        use DbDriver::{Mysql, Postgres, Sqlite};
        assert_eq!(
            lit(Mysql, Class::Integer, "18446744073709551615")?,
            "18446744073709551615"
        );
        assert_eq!(
            lit(Mysql, Class::Decimal, "-0.000000000000000000000000000001")?,
            "-0.000000000000000000000000000001"
        );
        for (c, v) in [
            (Class::Integer, "1.5"),
            (Class::Integer, ""),
            (Class::Decimal, "abc"),
            (Class::Decimal, "1; DROP"),
            (Class::Bit, "2"),
            (Class::Binary, "zz"),
            (Class::Binary, "0xABC"),
            (Class::Float, "1e"),
        ] {
            assert!(lit(Mysql, c, v).is_err(), "{c:?} {v}");
        }
        assert_eq!(lit(Mysql, Class::Binary, "0x")?, "X''");
        assert_eq!(lit(Mysql, Class::Bit, "101")?, "b'101'");
        assert_eq!(lit(Postgres, Class::Decimal, "NaN")?, "'NaN'");
        assert_eq!(lit(Postgres, Class::Binary, "0x00ff")?, r"E'\\x00ff'");
        assert!(lit(Postgres, Class::Text, "a\0b").is_err());
        assert_eq!(
            lit(Sqlite, Class::Integer, "9223372036854775807")?,
            "9223372036854775807"
        );
        assert!(lit(Sqlite, Class::Integer, "9223372036854775808").is_err());
        assert_eq!(lit(Sqlite, Class::Decimal, "2024-01-01")?, "'2024-01-01'");
        assert_eq!(lit(Sqlite, Class::Untyped, "007")?, "'007'");
        assert_eq!(lit(Sqlite, Class::Untyped, "7")?, "7");
        assert_eq!(
            literal(None, Class::Integer, "c", Flavor::new(Mysql))?,
            "NULL"
        );
        Ok(())
    }

    #[test]
    fn hex_text() {
        assert_eq!(hex(&[0, 255, 16]), "0x00FF10");
        assert_eq!(hex(&[]), "0x");
    }
}
