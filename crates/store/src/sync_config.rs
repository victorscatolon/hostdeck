use hostdeck_core::sync::SyncProviderConfig;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::json;

/// `SyncProviderConfig` não implementa `Serialize` de propósito (tem segredos). Este invólucro
/// existe só para gravá-la dentro de um valor cifrado.
#[derive(Debug, Clone)]
pub struct SavedSyncConfig(pub SyncProviderConfig);

impl Serialize for SavedSyncConfig {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use SyncProviderConfig as C;
        let mut value = match &self.0 {
            C::Folder { path } => json!({"type": "folder", "path": path}),
            C::S3 {
                endpoint,
                region,
                bucket,
                prefix,
                access_key_id,
                secret_access_key,
            } => json!({
                "type": "s3", "endpoint": endpoint, "region": region, "bucket": bucket,
                "prefix": prefix, "accessKeyId": access_key_id,
                "secretAccessKey": secret_access_key.expose(),
            }),
            C::WebDav {
                endpoint,
                username,
                password,
                root,
            } => json!({
                "type": "webDav", "endpoint": endpoint, "username": username,
                "password": password.expose(), "root": root,
            }),
            C::Sftp { host_id, root } => json!({"type": "sftp", "hostId": host_id, "root": root}),
            C::OAuth { service, root } => {
                json!({"type": "oAuth", "service": service, "root": root})
            }
        };
        let result = value.serialize(s);
        crate::change::wipe(&mut value);
        result
    }
}

impl<'de> Deserialize<'de> for SavedSyncConfig {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        SyncProviderConfig::deserialize(d).map(Self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hostdeck_core::Secret;
    use hostdeck_core::sync::OAuthService;

    #[test]
    fn every_provider_round_trips() {
        let all = [
            SyncProviderConfig::Folder { path: "p".into() },
            SyncProviderConfig::S3 {
                endpoint: Some("e".into()),
                region: "r".into(),
                bucket: "b".into(),
                prefix: "x".into(),
                access_key_id: "k".into(),
                secret_access_key: Secret::new("s3cret"),
            },
            SyncProviderConfig::WebDav {
                endpoint: "e".into(),
                username: "u".into(),
                password: Secret::new("pw"),
                root: "r".into(),
            },
            SyncProviderConfig::Sftp {
                host_id: "h".into(),
                root: "r".into(),
            },
            SyncProviderConfig::OAuth {
                service: OAuthService::OneDrive,
                root: "r".into(),
            },
        ];
        for config in all {
            let text = serde_json::to_string(&SavedSyncConfig(config.clone())).unwrap();
            let back: SavedSyncConfig = serde_json::from_str(&text).unwrap();
            // `Debug` esconde o segredo, então compare também o JSON.
            assert_eq!(format!("{:?}", back.0), format!("{config:?}"));
            assert_eq!(serde_json::to_string(&back).unwrap(), text);
        }
    }
}
