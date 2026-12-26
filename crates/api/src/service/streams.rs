//! Conversations: WebSocket and gRPC.
use super::Api;
use super::links::check_files;
use super::send::{Context, Flight, lock};
use crate::build;
use crate::vars::Resolver;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use portopus_core::api::*;
use portopus_core::{Error, ErrorCode, Result};
use portopus_http::stream::{self, GrpcCall, Outgoing};
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

/// Messages waiting to be sent.
const WAITING: usize = 64;
/// Conversations open at once.
const MAX_OPEN: usize = 50;

pub(super) struct Talk {
    outgoing: mpsc::Sender<Outgoing>,
    cancel: CancellationToken,
    flight: Arc<Flight>,
    context: Arc<Context>,
}

fn closed() -> Error {
    Error::not_found("the conversation is closed").with_detail("streamClosed")
}

impl Api {
    /// The address, the metadata and the definition, with the variables replaced.
    async fn grpc_call(&self, flight: &Flight, context: &Context) -> Result<GrpcCall> {
        let vars = flight.variables(context);
        let mut vars = Resolver::new(&self.0.store, &vars, true);
        let ready = flight
            .prepare(context, &context.request, &context.auth, &mut vars)
            .await?;
        let grpc = &context.request.grpc;
        let mut out = ApiGrpc {
            service: vars.text(&grpc.service).await?,
            method: vars.text(&grpc.method).await?,
            message: vars.text(&grpc.message).await?,
            proto_paths: Vec::new(),
            include_paths: Vec::new(),
            ..grpc.clone()
        };
        if !grpc.reflection {
            for path in &grpc.proto_paths {
                out.proto_paths.push(build::local_path(path)?.to_owned());
            }
            for path in &grpc.include_paths {
                out.include_paths.push(build::local_path(path)?.to_owned());
            }
            if let Some(allowed) = &context.files {
                let files = [out.proto_paths.clone(), out.include_paths.clone()].concat();
                check_files(files, allowed.clone()).await?;
            }
        }
        flight.hide(vars.used);
        Ok(GrpcCall {
            grpc: out,
            request: ready,
        })
    }

    /// Returns when it opened, or when it failed. The events go on until the end.
    pub async fn stream_open(
        &self,
        call: ApiCall,
        events: impl Fn(ApiStreamEvent) + Send + Sync + 'static,
        cancel: &CancellationToken,
    ) -> Result<String> {
        let context = Arc::new(self.context(&call).await?);
        if context.request.kind == ApiRequestKind::Http {
            return Err(Error::invalid("the request is not a conversation"));
        }
        if lock(&self.0.streams).len() >= MAX_OPEN {
            return Err(Error::invalid("too many conversations are open"));
        }
        // It ends with the vault, not with the command.
        let end = self.until_locked();
        let flight = Arc::new(
            Flight::new(
                self,
                &call.request.collection_id,
                call.environment_id.as_deref(),
                call.host_id.as_deref(),
                end.clone(),
            )
            .await?,
        );
        let (outgoing, receiver) = mpsc::channel(WAITING);
        let ready = match context.request.kind {
            ApiRequestKind::Grpc => Ready::Grpc(Box::new(self.grpc_call(&flight, &context).await?)),
            _ => {
                let vars = flight.variables(&context);
                let mut vars = Resolver::new(&self.0.store, &vars, true);
                let request = (flight)
                    .prepare(&context, &context.request, &context.auth, &mut vars)
                    .await?;
                Ready::WebSocket(Box::new(request))
            }
        };
        let id = portopus_core::new_id();
        let talk = Talk {
            outgoing,
            cancel: end.clone(),
            flight: flight.clone(),
            context,
        };
        lock(&self.0.streams).insert(id.clone(), talk);
        let (opened, wait) = oneshot::channel();
        let (inner, own) = (Arc::downgrade(&self.0), id.clone());
        let engine = self.0.clone();
        let collection_id = call.request.collection_id;
        tokio::spawn(async move {
            let opened = std::sync::Mutex::new(Some(opened));
            let tell = |mut event: ApiStreamEvent| {
                match &mut event {
                    // What the user wrote may have secrets in the place of variables.
                    ApiStreamEvent::Message { message }
                        if message.direction == ApiDirection::Sent && !message.binary =>
                    {
                        flight.mask().text(&mut message.data);
                    }
                    ApiStreamEvent::Open { .. } | ApiStreamEvent::Failed { .. } => {
                        if let Some(opened) = lock(&opened).take() {
                            let _ = opened.send(());
                        }
                    }
                    _ => {}
                }
                events(event);
            };
            match ready {
                Ready::Grpc(call) => {
                    stream::grpc(&engine.engine, *call, receiver, &tell, &end).await;
                }
                Ready::WebSocket(request) => {
                    stream::websocket(&engine.engine, *request, receiver, &tell, &end).await;
                }
            }
            drop(engine);
            if let Some(inner) = inner.upgrade() {
                lock(&inner.streams).remove(&own);
                Api(inner).save_cookies(&collection_id).await;
            }
        });
        tokio::select! {
            // Also when it ended without opening.
            _ = wait => {}
            () = cancel.cancelled() => {
                self.stream_drop(&id);
                return Err(Error::cancelled());
            }
        }
        Ok(id)
    }

    fn stream_drop(&self, id: &str) {
        if let Some(talk) = lock(&self.0.streams).remove(id) {
            talk.cancel.cancel();
        }
    }

    /// `data` is base64 when binary. Variables in a text are replaced.
    pub async fn stream_send(&self, id: &str, data: &str, binary: bool) -> Result<()> {
        let (outgoing, flight, context) = {
            let streams = lock(&self.0.streams);
            let talk = streams.get(id).ok_or_else(closed)?;
            (
                talk.outgoing.clone(),
                talk.flight.clone(),
                talk.context.clone(),
            )
        };
        let message = if binary {
            let data = STANDARD.decode(data.trim());
            Outgoing::Binary(data.map_err(|_| Error::invalid("the message is not base64"))?)
        } else {
            let vars = flight.variables(&context);
            let mut vars = Resolver::new(&self.0.store, &vars, true);
            let text = vars.text(data).await?;
            flight.hide(vars.used);
            Outgoing::Text(text)
        };
        outgoing.send(message).await.map_err(|_| closed())
    }

    /// `finish` only says there is nothing else to send. Closing one that already ended is fine.
    pub async fn stream_close(&self, id: &str, finish: bool) -> Result<()> {
        let outgoing = lock(&self.0.streams).get(id).map(|t| t.outgoing.clone());
        let Some(outgoing) = outgoing else {
            return Ok(());
        };
        let message = if finish {
            Outgoing::Finish
        } else {
            Outgoing::Close
        };
        if outgoing.try_send(message).is_err() && !finish {
            // It does not read what is sent to it anymore.
            self.stream_drop(id);
        }
        Ok(())
    }

    pub async fn grpc_services(
        &self,
        call: ApiCall,
        cancel: &CancellationToken,
    ) -> Result<Vec<ApiGrpcService>> {
        let context = self.context(&call).await?;
        if context.request.kind != ApiRequestKind::Grpc {
            return Err(Error::new(
                ErrorCode::InvalidInput,
                "the request is not gRPC",
            ));
        }
        let flight = Flight::new(
            self,
            &call.request.collection_id,
            call.environment_id.as_deref(),
            call.host_id.as_deref(),
            cancel.clone(),
        )
        .await?;
        let ready = self.grpc_call(&flight, &context).await?;
        stream::grpc_services(&self.0.engine, ready, cancel).await
    }
}

enum Ready {
    Grpc(Box<GrpcCall>),
    WebSocket(Box<portopus_http::Request>),
}
