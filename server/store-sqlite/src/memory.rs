//! MemoryIndexStore 어댑터. 프로젝트 메모리 청크와 임베딩 벡터(f32 little-endian BLOB).

use domain::{
    ids::ProjectId,
    memory::{ChunkVector, ItemTimes, MemoryIndexStore, ProjectDoc, ProjectDocStore},
    session::StoreError,
};
use rusqlite::{OptionalExtension as _, params};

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
CREATE TABLE IF NOT EXISTS memory_items (
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    item_id TEXT NOT NULL,
    added_ms INTEGER NOT NULL,
    used_ms INTEGER NOT NULL,
    PRIMARY KEY (project_id, item_id)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS memory_budgets (
    project_id TEXT NOT NULL PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
    tokens INTEGER NOT NULL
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

    fn put_chunk_vectors(
        &self,
        project: &ProjectId,
        model: &str,
        chunks: &[ChunkVector],
    ) -> Result<(), StoreError> {
        let (project, model) = (project.as_str().to_owned(), model.to_owned());
        let chunks = chunks.to_vec();
        self.call(move |connection| {
            let transaction = connection.transaction()?;
            for chunk in &chunks {
                let bytes: Vec<u8> = chunk.vector.iter().flat_map(|v| v.to_le_bytes()).collect();
                transaction.execute(
                    "INSERT OR REPLACE INTO memory_chunks (project_id, model, hash, text, vector)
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

    fn delete_chunk_vectors(
        &self,
        project: &ProjectId,
        model: &str,
        hashes: &[u64],
    ) -> Result<(), StoreError> {
        let (project, model) = (project.as_str().to_owned(), model.to_owned());
        let hashes = hashes.to_vec();
        self.call(move |connection| {
            let transaction = connection.transaction()?;
            for hash in &hashes {
                transaction.execute(
                    "DELETE FROM memory_chunks WHERE project_id = ?1 AND model = ?2 AND hash = ?3",
                    params![project, model, i64::from_le_bytes(hash.to_le_bytes())],
                )?;
            }
            transaction.commit()
        })
    }

    fn clear_chunk_vectors(&self, project: &ProjectId) -> Result<(), StoreError> {
        let project = project.as_str().to_owned();
        self.call(move |connection| {
            connection.execute(
                "DELETE FROM memory_chunks WHERE project_id = ?1",
                params![project],
            )?;
            Ok(())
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

    fn item_times(&self, project: &ProjectId) -> Result<Vec<ItemTimes>, StoreError> {
        let project = project.as_str().to_owned();
        self.call(move |connection| {
            let mut query = connection.prepare(
                "SELECT item_id, added_ms, used_ms FROM memory_items WHERE project_id = ?1",
            )?;
            let rows = query.query_map(params![project], |row| {
                Ok(ItemTimes {
                    id: row.get(0)?,
                    added_ms: row.get(1)?,
                    used_ms: row.get(2)?,
                })
            })?;
            rows.collect()
        })
    }

    fn replace_item_times(
        &self,
        project: &ProjectId,
        items: &[ItemTimes],
    ) -> Result<(), StoreError> {
        let project = project.as_str().to_owned();
        let items = items.to_vec();
        self.call(move |connection| {
            let transaction = connection.transaction()?;
            transaction.execute(
                "DELETE FROM memory_items WHERE project_id = ?1",
                params![project],
            )?;
            for item in &items {
                transaction.execute(
                    "INSERT OR REPLACE INTO memory_items (project_id, item_id, added_ms, used_ms)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![project, item.id, item.added_ms, item.used_ms],
                )?;
            }
            transaction.commit()
        })
    }

    fn memory_budget(&self, project: &ProjectId) -> Result<Option<u64>, StoreError> {
        let project = project.as_str().to_owned();
        self.call(move |connection| {
            connection
                .query_row(
                    "SELECT tokens FROM memory_budgets WHERE project_id = ?1",
                    params![project],
                    |row| row.get::<_, i64>(0),
                )
                .optional()
                .map(|tokens| tokens.and_then(|tokens| u64::try_from(tokens).ok()))
        })
    }

    fn set_memory_budget(&self, project: &ProjectId, tokens: u64) -> Result<(), StoreError> {
        let project = project.as_str().to_owned();
        let tokens = i64::try_from(tokens).unwrap_or(i64::MAX);
        self.call(move |connection| {
            connection.execute(
                "INSERT INTO memory_budgets (project_id, tokens) VALUES (?1, ?2)
                 ON CONFLICT (project_id) DO UPDATE SET tokens = excluded.tokens",
                params![project, tokens],
            )?;
            Ok(())
        })
    }
}
