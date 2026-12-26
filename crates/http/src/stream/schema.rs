//! Descriptions of gRPC services, from `.proto` files or from what the server says.
use portopus_core::api::{ApiGrpc, ApiGrpcMethod, ApiGrpcService};
use portopus_core::{Error, Result};
use prost_reflect::prost_types::FileDescriptorProto;
use prost_reflect::{DescriptorPool, FieldDescriptor, Kind, MessageDescriptor, MethodDescriptor};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Of a template, which grows fast with nested messages.
const MAX_FIELDS: usize = 1000;
const MAX_DEPTH: usize = 8;

/// Reads files: call it where blocking is allowed.
pub(super) fn compile(grpc: &ApiGrpc) -> Result<DescriptorPool> {
    let files: Vec<&Path> = grpc
        .proto_paths
        .iter()
        .filter(|p| !p.trim().is_empty())
        .map(Path::new)
        .collect();
    if files.is_empty() {
        return Err(Error::invalid(
            "choose a .proto file or use the reflection of the server",
        ));
    }
    let mut includes: Vec<PathBuf> = grpc
        .include_paths
        .iter()
        .filter(|p| !p.trim().is_empty())
        .map(PathBuf::from)
        .collect();
    for file in &files {
        std::fs::metadata(file).map_err(|e| {
            let error = Error::from(e);
            Error::new(
                error.code,
                format!("could not read {}: {}", file.display(), error.message),
            )
        })?;
        // Without any, imports are looked for next to each file.
        if let Some(parent) = file.parent()
            && !includes.iter().any(|i| file.starts_with(i))
        {
            includes.push(parent.to_owned());
        }
    }
    let invalid = |e: protox::Error| Error::invalid(format!("invalid .proto: {e}"));
    let mut compiler = protox::Compiler::new(includes).map_err(invalid)?;
    compiler.include_imports(true);
    for file in files {
        compiler.open_file(file).map_err(invalid)?;
    }
    Ok(compiler.descriptor_pool())
}

/// Joins the files, in any order. Those of Google may be missing: they are known.
pub(super) fn assemble(mut files: Vec<FileDescriptorProto>) -> Result<DescriptorPool> {
    let known = DescriptorPool::global();
    let mut have: BTreeSet<String> = files.iter().map(|f| f.name().to_owned()).collect();
    let mut at = 0;
    while at < files.len() {
        for name in files[at].dependency.clone() {
            if !have.contains(&name)
                && let Some(file) = known.get_file_by_name(&name)
            {
                have.insert(name);
                files.push(file.file_descriptor_proto().clone());
            }
        }
        at += 1;
    }
    let mut pool = DescriptorPool::new();
    pool.add_file_descriptor_protos(files).map_err(|e| {
        Error::invalid("the server describes its services in an invalid way")
            .with_detail(e.to_string())
    })?;
    Ok(pool)
}

pub(super) fn method(pool: &DescriptorPool, grpc: &ApiGrpc) -> Result<MethodDescriptor> {
    let service = pool
        .get_service_by_name(grpc.service.trim())
        .ok_or_else(|| Error::not_found(format!("gRPC service {}", grpc.service)))?;
    service
        .methods()
        .find(|m| m.name() == grpc.method.trim())
        .ok_or_else(|| Error::not_found(format!("gRPC method {}", grpc.method)))
}

/// `only`: names the server listed, when it did.
pub(super) fn services(pool: &DescriptorPool, only: Option<&[String]>) -> Vec<ApiGrpcService> {
    let mut out: Vec<ApiGrpcService> = pool
        .services()
        .filter(|s| only.is_none_or(|names| names.iter().any(|n| n == s.full_name())))
        .map(|service| ApiGrpcService {
            name: service.full_name().to_owned(),
            methods: service
                .methods()
                .map(|m| ApiGrpcMethod {
                    name: m.name().to_owned(),
                    client_streaming: m.is_client_streaming(),
                    server_streaming: m.is_server_streaming(),
                    template: template(&m.input()),
                })
                .collect(),
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Message with every field and a default value.
fn template(message: &MessageDescriptor) -> String {
    let mut out = String::new();
    let mut left = MAX_FIELDS;
    write_message(message, &mut Vec::new(), &mut left, &mut out);
    crate::body::pretty_json(&out).unwrap_or(out)
}

fn write_message(
    message: &MessageDescriptor,
    inside: &mut Vec<String>,
    left: &mut usize,
    out: &mut String,
) {
    // These have a form of their own in JSON.
    let own = match message.full_name() {
        "google.protobuf.Timestamp" => Some("\"1970-01-01T00:00:00Z\""),
        "google.protobuf.Duration" => Some("\"0s\""),
        "google.protobuf.FieldMask"
        | "google.protobuf.StringValue"
        | "google.protobuf.BytesValue" => Some("\"\""),
        "google.protobuf.BoolValue" => Some("false"),
        "google.protobuf.Int32Value"
        | "google.protobuf.UInt32Value"
        | "google.protobuf.Int64Value"
        | "google.protobuf.UInt64Value"
        | "google.protobuf.FloatValue"
        | "google.protobuf.DoubleValue" => Some("0"),
        "google.protobuf.Value" => Some("null"),
        "google.protobuf.ListValue" => Some("[]"),
        "google.protobuf.Struct" | "google.protobuf.Any" | "google.protobuf.Empty" => Some("{}"),
        _ => None,
    };
    if let Some(own) = own {
        out.push_str(own);
        return;
    }
    let name = message.full_name().to_owned();
    if inside.contains(&name) || inside.len() >= MAX_DEPTH {
        out.push_str("{}");
        return;
    }
    inside.push(name);
    out.push('{');
    let mut first = true;
    let mut chosen = BTreeSet::new();
    let mut fields: Vec<FieldDescriptor> = message.fields().collect();
    // In the order of the file, not of the numbers.
    let order: Vec<&str> = message
        .descriptor_proto()
        .field
        .iter()
        .map(|f| f.name())
        .collect();
    fields.sort_by_key(|f| order.iter().position(|n| *n == f.name()));
    for field in fields {
        if *left == 0 {
            break;
        }
        // Only one field of each `oneof` can be set.
        if let Some(group) = field.containing_oneof()
            && !group.is_synthetic()
            && !chosen.insert(group.name().to_owned())
        {
            continue;
        }
        *left -= 1;
        if !std::mem::take(&mut first) {
            out.push(',');
        }
        out.push_str(&serde_json::to_string(field.json_name()).unwrap_or_default());
        out.push(':');
        if let (true, Kind::Message(entry)) = (field.is_map(), field.kind()) {
            let key = match entry.map_entry_key_field().kind() {
                Kind::String => "\"key\"",
                Kind::Bool => "\"false\"",
                _ => "\"0\"",
            };
            out.push('{');
            out.push_str(key);
            out.push(':');
            write_value(&entry.map_entry_value_field(), inside, left, out);
            out.push('}');
        } else if field.is_list() {
            out.push('[');
            write_value(&field, inside, left, out);
            out.push(']');
        } else {
            write_value(&field, inside, left, out);
        }
    }
    out.push('}');
    inside.pop();
}

fn write_value(
    field: &FieldDescriptor,
    inside: &mut Vec<String>,
    left: &mut usize,
    out: &mut String,
) {
    match field.kind() {
        Kind::Message(message) => write_message(&message, inside, left, out),
        Kind::Enum(kind) if kind.full_name() == "google.protobuf.NullValue" => {
            out.push_str("null");
        }
        Kind::Enum(kind) => {
            let name = kind.default_value().name().to_owned();
            out.push_str(&serde_json::to_string(&name).unwrap_or_default());
        }
        Kind::Bool => out.push_str("false"),
        Kind::String | Kind::Bytes => out.push_str("\"\""),
        _ => out.push('0'),
    }
}
