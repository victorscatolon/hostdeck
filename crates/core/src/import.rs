//! Importação de hosts e bancos de outros programas.
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ImportSource {
    Winscp,
    Dbeaver,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ImportPassword {
    #[default]
    None,
    Saved,
    /// Protegida por uma senha mestra do programa de origem.
    Unreadable,
}

/// O que a interface mostra antes de importar. Segredos nunca vêm aqui.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ImportEntry {
    pub id: String,
    pub name: String,
    pub folder: Option<String>,
    /// Endereço resumido, como `usuario@host:22`, ou o arquivo do SQLite.
    pub target: String,
    /// Servidores SSH no caminho, do mais próximo ao mais distante.
    pub via: Vec<String>,
    pub password: ImportPassword,
    /// Protocolo ou driver que o Hostdeck não atende; a entrada não pode ser importada.
    pub unsupported: Option<String>,
    /// Opções presentes na origem e sem equivalente aqui.
    pub ignored: Vec<String>,
    /// Já há um cadastro com o mesmo destino.
    pub exists: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ImportPreview {
    /// Arquivo ou pasta de onde as entradas vieram.
    pub path: String,
    pub entries: Vec<ImportEntry>,
}

/// Quantos cadastros foram criados, contando os hosts de salto e de túnel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ImportSummary {
    pub hosts: u32,
    pub databases: u32,
}
