//! MemoryIndexStore 어댑터. 프로젝트 메모리 청크와 임베딩 벡터(f32 little-endian BLOB).

use domain::{
    ids::ProjectId,
    memory::{ChunkVector, MemoryIndexStore, ProjectDoc, ProjectDocStore},
    session::StoreError,
};
use rusqlite::params;

use crate::SqliteStore;

pub(crate) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS memory_chunks (
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    model TEXT NOT NULL,
    hash INTEGER NOT NULL,
    text TEXT NOT NULL,
    vector BLOB NOT NULL,
    PRIMARY KEY (project_id, model, hash)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS project_docs (
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    key TEXT NOT NULL,
    title TEXT NOT NULL,
    text TEXT NOT NULL,
    updated_ms INTEGER NOT NULL,
    PRIMARY KEY (project_id, kind, key)
) WITHOUT ROWID;
";

impl MemoryIndexStore for SqliteStore {
    fn chunk_vectors(
        &self,
        project: &ProjectId,
        model: &str,
    ) -> Result<Vec<ChunkVector>, StoreError> {
        let (project, model) = (project.as_str().to_owned(), model.to_owned());
        self.call(move |connection| {
            let mut query = connection.prepare(
                "SELECT hash, text, vector FROM memory_chunks WHERE project_id = ?1 AND model = ?2",
            )?;
            let rows = query.query_map(params![project, model], |row| {
                let hash: i64 = row.get(0)?;
                let bytes: Vec<u8> = row.get(2)?;
                Ok(ChunkVector {
                    hash: u64::from_le_bytes(hash.to_le_bytes()),
                    text: row.get(1)?,
                    vector: bytes
                        .chunks_exact(4)
                        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                        .collect(),
                })
            })?;
            rows.collect()
        })
    }

    fn replace_chunk_vectors(
        &self,
        project: &ProjectId,
        model: &str,
        chunks: &[ChunkVector],
    ) -> Result<(), StoreError> {
        let (project, model) = (project.as_str().to_owned(), model.to_owned());
        let chunks = chunks.to_vec();
        self.call(move |connection| {
            let transaction = connection.transaction()?;
            transaction.execute(
                "DELETE FROM memory_chunks WHERE project_id = ?1",
                params![project],
            )?;
            for chunk in &chunks {
                let bytes: Vec<u8> = chunk.vector.iter().flat_map(|v| v.to_le_bytes()).collect();
                transaction.execute(
                    "INSERT INTO memory_chunks (project_id, model, hash, text, vector)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![
                        project,
                        model,
                        i64::from_le_bytes(chunk.hash.to_le_bytes()),
                        chunk.text,
                        bytes
                    ],
                )?;
            }
            transaction.commit()
        })
    }
}

impl ProjectDocStore for SqliteStore {
    fn project_docs(&self, project: &ProjectId) -> Result<Vec<ProjectDoc>, StoreError> {
        let project = project.as_str().to_owned();
        self.call(move |connection| {
            let mut query = connection.prepare(
                "SELECT kind, key, title, text, updated_ms FROM project_docs
                 WHERE project_id = ?1 ORDER BY updated_ms",
            )?;
            let rows = query.query_map(params![project], |row| {
                Ok(ProjectDoc {
                    kind: row.get(0)?,
                    key: row.get(1)?,
                    title: row.get(2)?,
                    text: row.get(3)?,
                    updated_ms: row.get(4)?,
                })
            })?;
            rows.collect()
        })
    }

    fn put_project_doc(&self, project: &ProjectId, doc: &ProjectDoc) -> Result<(), StoreError> {
        let project = project.as_str().to_owned();
        let doc = doc.clone();
        self.call(move |connection| {
            connection.execute(
                "INSERT INTO project_docs (project_id, kind, key, title, text, updated_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (project_id, kind, key)
                 DO UPDATE SET title = excluded.title, text = excluded.text, updated_ms = excluded.updated_ms",
                params![project, doc.kind, doc.key, doc.title, doc.text, doc.updated_ms],
            )?;
            Ok(())
        })
    }

    fn delete_project_doc(
        &self,
        project: &ProjectId,
        kind: &str,
        key: &str,
    ) -> Result<(), StoreError> {
        let (project, kind, key) = (project.as_str().to_owned(), kind.to_owned(), key.to_owned());
        self.call(move |connection| {
            connection.execute(
                "DELETE FROM project_docs WHERE project_id = ?1 AND kind = ?2 AND key = ?3",
                params![project, kind, key],
            )?;
            Ok(())
        })
    }
}
