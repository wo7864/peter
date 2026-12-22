//! ProjectStore 어댑터. 프로젝트, 세션 연결, 아티팩트와 그 버전.

use domain::{
    ids::{ArtifactId, ProjectId, SessionId},
    project::{
        Artifact, ArtifactVersion, ArtifactVersionInfo, Project, ProjectRole, ProjectSession,
        ProjectStore,
    },
    session::StoreError,
};
use rusqlite::{Connection, OptionalExtension, params};

use crate::{SqliteStore, to_i64, to_u64};

pub(crate) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS projects (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    instructions TEXT NOT NULL,
    memory TEXT NOT NULL,
    coordinator TEXT,
    is_default INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    icon TEXT,
    color TEXT,
    is_chief INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS project_folders (
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    path TEXT NOT NULL,
    PRIMARY KEY (project_id, path)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS project_sessions (
    session_id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    role TEXT NOT NULL,
    resolved INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    pending TEXT
);
CREATE TABLE IF NOT EXISTS artifacts (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    kind TEXT NOT NULL,
    project_id TEXT,
    session_id TEXT,
    version INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS artifact_versions (
    artifact_id TEXT NOT NULL REFERENCES artifacts(id) ON DELETE CASCADE,
    version INTEGER NOT NULL,
    content TEXT NOT NULL,
    note TEXT,
    session_id TEXT,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (artifact_id, version)
) WITHOUT ROWID;
";

const PROJECT_COLUMNS: &str =
    "id, name, instructions, memory, coordinator, is_default, created_at, icon, color, is_chief";
const ARTIFACT_COLUMNS: &str =
    "id, title, kind, project_id, session_id, version, created_at, updated_at";

/// 폴더는 [`with_folders`]가 채운다.
fn read_project(row: &rusqlite::Row<'_>) -> rusqlite::Result<Project> {
    Ok(Project {
        id: ProjectId::new(row.get::<_, String>(0)?),
        name: row.get(1)?,
        folders: Vec::new(),
        instructions: row.get(2)?,
        memory: row.get(3)?,
        coordinator: row.get::<_, Option<String>>(4)?.map(SessionId::new),
        is_default: row.get::<_, i64>(5)? != 0,
        created_at: to_u64(row.get(6)?),
        icon: row.get(7)?,
        color: row.get(8)?,
        is_chief: row.get::<_, i64>(9)? != 0,
    })
}

fn with_folders(connection: &Connection, mut project: Project) -> rusqlite::Result<Project> {
    let mut query = connection.prepare_cached(
        "SELECT path FROM project_folders WHERE project_id = ?1 ORDER BY position",
    )?;
    project.folders = query
        .query_map([project.id.as_str()], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(project)
}

fn write_folders(connection: &Connection, project: &Project) -> rusqlite::Result<()> {
    connection.execute(
        "DELETE FROM project_folders WHERE project_id = ?1",
        [project.id.as_str()],
    )?;
    let mut insert = connection.prepare_cached(
        "INSERT OR IGNORE INTO project_folders (project_id, position, path) VALUES (?1, ?2, ?3)",
    )?;
    for (position, path) in project.folders.iter().enumerate() {
        insert.execute(params![
            project.id.as_str(),
            i64::try_from(position).unwrap_or(i64::MAX),
            path
        ])?;
    }
    Ok(())
}

fn read_link(row: &rusqlite::Row<'_>) -> rusqlite::Result<ProjectSession> {
    let role: String = row.get(2)?;
    Ok(ProjectSession {
        session: SessionId::new(row.get::<_, String>(0)?),
        project: ProjectId::new(row.get::<_, String>(1)?),
        role: ProjectRole::parse(&role).unwrap_or(ProjectRole::Thread),
        resolved: row.get::<_, i64>(3)? != 0,
        pending: row.get(4)?,
    })
}

fn read_artifact(row: &rusqlite::Row<'_>) -> rusqlite::Result<Artifact> {
    Ok(Artifact {
        id: ArtifactId::new(row.get::<_, String>(0)?),
        title: row.get(1)?,
        kind: row.get(2)?,
        project: row.get::<_, Option<String>>(3)?.map(ProjectId::new),
        session: row.get::<_, Option<String>>(4)?.map(SessionId::new),
        version: u32::try_from(row.get::<_, i64>(5)?).unwrap_or_default(),
        created_at: to_u64(row.get(6)?),
        updated_at: to_u64(row.get(7)?),
    })
}

impl ProjectStore for SqliteStore {
    fn create_project(&self, project: &Project) -> Result<(), StoreError> {
        let project = project.clone();
        self.call(move |connection| {
            let tx = connection.transaction()?;
            tx.execute(
                &format!(
                    "INSERT INTO projects ({PROJECT_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)"
                ),
                params![
                    project.id.as_str(),
                    project.name,
                    project.instructions,
                    project.memory,
                    project.coordinator.as_ref().map(SessionId::as_str),
                    i64::from(project.is_default),
                    to_i64(project.created_at),
                    project.icon,
                    project.color,
                    i64::from(project.is_chief)
                ],
            )?;
            write_folders(&tx, &project)?;
            tx.commit()
        })
    }

    fn get_project(&self, id: &ProjectId) -> Result<Option<Project>, StoreError> {
        let id = id.as_str().to_owned();
        self.call(move |connection| {
            let found = connection
                .query_row(
                    &format!("SELECT {PROJECT_COLUMNS} FROM projects WHERE id = ?1"),
                    [id],
                    read_project,
                )
                .optional()?;
            found
                .map(|project| with_folders(connection, project))
                .transpose()
        })
    }

    fn list_projects(&self) -> Result<Vec<Project>, StoreError> {
        self.call(|connection| {
            let projects: Vec<Project> = {
                let mut query = connection.prepare(&format!(
                    "SELECT {PROJECT_COLUMNS} FROM projects ORDER BY created_at DESC"
                ))?;
                query
                    .query_map([], read_project)?
                    .collect::<rusqlite::Result<_>>()?
            };
            projects
                .into_iter()
                .map(|project| with_folders(connection, project))
                .collect()
        })
    }

    fn update_project(&self, project: &Project) -> Result<(), StoreError> {
        let project = project.clone();
        self.call(move |connection| {
            let tx = connection.transaction()?;
            tx.execute(
                "UPDATE projects SET name = ?2, instructions = ?3, memory = ?4, coordinator = ?5, is_default = ?6,
                     icon = ?7, color = ?8
                 WHERE id = ?1",
                params![
                    project.id.as_str(),
                    project.name,
                    project.instructions,
                    project.memory,
                    project.coordinator.as_ref().map(SessionId::as_str),
                    i64::from(project.is_default),
                    project.icon,
                    project.color
                ],
            )?;
            write_folders(&tx, &project)?;
            tx.commit()
        })
    }

    fn delete_project(&self, id: &ProjectId) -> Result<(), StoreError> {
        let id = id.as_str().to_owned();
        self.call(move |connection| {
            connection.execute("DELETE FROM project_sessions WHERE project_id = ?1", [&id])?;
            connection.execute("DELETE FROM project_folders WHERE project_id = ?1", [&id])?;
            connection.execute("DELETE FROM projects WHERE id = ?1", [&id])?;
            Ok(())
        })
    }

    fn link_session(&self, link: &ProjectSession) -> Result<(), StoreError> {
        let link = link.clone();
        self.call(move |connection| {
            connection.execute(
                "INSERT INTO project_sessions (session_id, project_id, role, resolved, created_at, pending)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (session_id) DO UPDATE SET
                     project_id = excluded.project_id, role = excluded.role, resolved = excluded.resolved,
                     pending = excluded.pending",
                params![
                    link.session.as_str(),
                    link.project.as_str(),
                    link.role.as_str(),
                    i64::from(link.resolved),
                    to_i64(crate::now_millis()),
                    link.pending
                ],
            )?;
            Ok(())
        })
    }

    fn unlink_session(&self, session: &SessionId) -> Result<(), StoreError> {
        let session = session.as_str().to_owned();
        self.call(move |connection| {
            connection.execute(
                "DELETE FROM project_sessions WHERE session_id = ?1",
                [session],
            )?;
            Ok(())
        })
    }

    fn session_link(&self, session: &SessionId) -> Result<Option<ProjectSession>, StoreError> {
        let session = session.as_str().to_owned();
        self.call(move |connection| {
            connection
                .query_row(
                    "SELECT session_id, project_id, role, resolved, pending FROM project_sessions WHERE session_id = ?1",
                    [session],
                    read_link,
                )
                .optional()
        })
    }

    fn project_sessions(&self, project: &ProjectId) -> Result<Vec<ProjectSession>, StoreError> {
        let project = project.as_str().to_owned();
        self.call(move |connection| {
            let mut query = connection.prepare(
                "SELECT session_id, project_id, role, resolved, pending FROM project_sessions
                 WHERE project_id = ?1 ORDER BY created_at",
            )?;
            query.query_map([project], read_link)?.collect()
        })
    }

    fn all_session_links(&self) -> Result<Vec<ProjectSession>, StoreError> {
        self.call(|connection| {
            let mut query = connection.prepare(
                "SELECT session_id, project_id, role, resolved, pending FROM project_sessions ORDER BY created_at",
            )?;
            query.query_map([], read_link)?.collect()
        })
    }

    fn set_resolved(&self, session: &SessionId, resolved: bool) -> Result<(), StoreError> {
        let session = session.as_str().to_owned();
        self.call(move |connection| {
            connection.execute(
                "UPDATE project_sessions SET resolved = ?2 WHERE session_id = ?1",
                params![session, i64::from(resolved)],
            )?;
            Ok(())
        })
    }

    fn set_pending(&self, session: &SessionId, pending: Option<&str>) -> Result<(), StoreError> {
        let session = session.as_str().to_owned();
        let pending = pending.map(str::to_owned);
        self.call(move |connection| {
            connection.execute(
                "UPDATE project_sessions SET pending = ?2 WHERE session_id = ?1",
                params![session, pending],
            )?;
            Ok(())
        })
    }

    fn publish_artifact(
        &self,
        artifact: &Artifact,
        content: &str,
        note: Option<&str>,
    ) -> Result<Artifact, StoreError> {
        let artifact = artifact.clone();
        let content = content.to_owned();
        let note = note.map(str::to_owned);
        self.call(move |connection| {
            let tx = connection.transaction()?;
            let existing: Option<(i64, i64)> = tx
                .query_row(
                    "SELECT version, created_at FROM artifacts WHERE id = ?1",
                    [artifact.id.as_str()],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            let now = to_i64(artifact.updated_at);
            let (version, created_at) = match existing {
                Some((version, created_at)) => (version + 1, created_at),
                None => (1, now),
            };
            tx.execute(
                &format!(
                    "INSERT INTO artifacts ({ARTIFACT_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                     ON CONFLICT (id) DO UPDATE SET title = excluded.title, kind = excluded.kind,
                         session_id = excluded.session_id, version = excluded.version,
                         updated_at = excluded.updated_at,
                         project_id = COALESCE(artifacts.project_id, excluded.project_id)"
                ),
                params![
                    artifact.id.as_str(),
                    artifact.title,
                    artifact.kind,
                    artifact.project.as_ref().map(ProjectId::as_str),
                    artifact.session.as_ref().map(SessionId::as_str),
                    version,
                    created_at,
                    now
                ],
            )?;
            tx.execute(
                "INSERT INTO artifact_versions (artifact_id, version, content, note, session_id, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    artifact.id.as_str(),
                    version,
                    content,
                    note,
                    artifact.session.as_ref().map(SessionId::as_str),
                    now
                ],
            )?;
            let saved = tx.query_row(
                &format!("SELECT {ARTIFACT_COLUMNS} FROM artifacts WHERE id = ?1"),
                [artifact.id.as_str()],
                read_artifact,
            )?;
            tx.commit()?;
            Ok(saved)
        })
    }

    fn get_artifact(&self, id: &ArtifactId) -> Result<Option<Artifact>, StoreError> {
        let id = id.as_str().to_owned();
        self.call(move |connection| {
            connection
                .query_row(
                    &format!("SELECT {ARTIFACT_COLUMNS} FROM artifacts WHERE id = ?1"),
                    [id],
                    read_artifact,
                )
                .optional()
        })
    }

    fn list_artifacts(&self, project: Option<&ProjectId>) -> Result<Vec<Artifact>, StoreError> {
        let project = project.map(|id| id.as_str().to_owned());
        self.call(move |connection| match project {
            Some(project) => {
                let mut query = connection.prepare(&format!(
                    "SELECT {ARTIFACT_COLUMNS} FROM artifacts WHERE project_id = ?1 ORDER BY updated_at DESC"
                ))?;
                query.query_map([project], read_artifact)?.collect()
            }
            None => {
                let mut query = connection.prepare(&format!(
                    "SELECT {ARTIFACT_COLUMNS} FROM artifacts ORDER BY updated_at DESC"
                ))?;
                query.query_map([], read_artifact)?.collect()
            }
        })
    }

    fn artifact_version(
        &self,
        id: &ArtifactId,
        version: Option<u32>,
    ) -> Result<Option<ArtifactVersion>, StoreError> {
        let id = id.as_str().to_owned();
        self.call(move |connection| {
            let read = |row: &rusqlite::Row<'_>| {
                Ok(ArtifactVersion {
                    artifact: ArtifactId::new(row.get::<_, String>(0)?),
                    version: u32::try_from(row.get::<_, i64>(1)?).unwrap_or_default(),
                    content: row.get(2)?,
                    note: row.get(3)?,
                    session: row.get::<_, Option<String>>(4)?.map(SessionId::new),
                    created_at: to_u64(row.get(5)?),
                })
            };
            let columns = "artifact_id, version, content, note, session_id, created_at";
            match version {
                Some(version) => connection
                    .query_row(
                        &format!(
                            "SELECT {columns} FROM artifact_versions WHERE artifact_id = ?1 AND version = ?2"
                        ),
                        params![id, i64::from(version)],
                        read,
                    )
                    .optional(),
                None => connection
                    .query_row(
                        &format!(
                            "SELECT {columns} FROM artifact_versions WHERE artifact_id = ?1
                             ORDER BY version DESC LIMIT 1"
                        ),
                        [id],
                        read,
                    )
                    .optional(),
            }
        })
    }

    fn artifact_versions(&self, id: &ArtifactId) -> Result<Vec<ArtifactVersionInfo>, StoreError> {
        let id = id.as_str().to_owned();
        self.call(move |connection| {
            let mut query = connection.prepare(
                "SELECT version, note, created_at FROM artifact_versions WHERE artifact_id = ?1
                 ORDER BY version DESC",
            )?;
            query
                .query_map([id], |row| {
                    Ok(ArtifactVersionInfo {
                        version: u32::try_from(row.get::<_, i64>(0)?).unwrap_or_default(),
                        note: row.get(1)?,
                        created_at: to_u64(row.get(2)?),
                    })
                })?
                .collect()
        })
    }

    fn delete_artifact(&self, id: &ArtifactId) -> Result<(), StoreError> {
        let id = id.as_str().to_owned();
        self.call(move |connection| {
            connection.execute("DELETE FROM artifacts WHERE id = ?1", [id])?;
            Ok(())
        })
    }
}
