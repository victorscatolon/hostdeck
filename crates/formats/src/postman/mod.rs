//! Postman: collections v2.0, v2.1 and v3, environments and globals.
use crate::detect::Source;
use crate::{Document, OutFile, WriteOptions};
use hostdeck_core::api::{ApiConversionNote, ApiFormat};
use hostdeck_core::{Error, Result};

pub mod names;
mod patch;
mod shared;
mod v2;
pub mod v3;

pub(crate) use shared::{parse_query, split_url};

pub fn read(source: &Source, format: ApiFormat) -> Result<Vec<Document>> {
    let value = source
        .value
        .as_ref()
        .ok_or_else(|| Error::invalid("the file is not JSON"))?;
    let doc = match format {
        ApiFormat::PostmanEnvironment | ApiFormat::PostmanGlobals => {
            v2::read_environment(value, format)?
        }
        _ => v2::read_collection(value, format)?,
    };
    Ok(vec![doc])
}

pub fn write(
    doc: &Document,
    format: ApiFormat,
    options: &WriteOptions,
) -> Result<(Vec<OutFile>, Vec<ApiConversionNote>)> {
    match format {
        ApiFormat::PostmanEnvironment => v2::write_environments(doc, false, options),
        ApiFormat::PostmanGlobals => v2::write_environments(doc, true, options),
        _ => v2::write_collection(doc, options, format == ApiFormat::Postman20),
    }
}
