use super::{Board, Column, Error, Project, Result, Settings, exact};
use rusqlite::{Connection, OpenFlags, Row};
use std::{
    collections::HashSet,
    fs,
    num::NonZeroU64,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

pub struct Store {
    root: PathBuf,
    projects: Vec<Project>,
}

impl Store {
    pub fn open(dir: &Path) -> Result<Self> {
        let root = dir.canonicalize().map_err(|_| Error::Database)?;
        let projects = read(&root.join("index.db"), |db| {
            schema(db, "projects", &["id", "name", "path"], &[])?;
            let mut ids = HashSet::new();
            let mut projects = vec![];
            let mut query = db
                .prepare("SELECT id,name,path FROM projects ORDER BY name COLLATE BINARY,id")
                .map_err(|_| Error::Schema)?;
            let mut rows = query.query([]).map_err(|_| Error::Schema)?;
            while let Some(row) = rows.next().map_err(|_| Error::Schema)? {
                let id = identity(row, 0)?;
                let name = identity(row, 1)?;
                let local_folder = PathBuf::from(identity(row, 2)?);
                if !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
                    || !ids.insert(id.clone())
                    || !local_folder.is_absolute()
                {
                    return Err(Error::Invalid);
                }
                projects.push(Project {
                    id,
                    name,
                    local_folder,
                });
            }
            Ok(projects)
        })?;
        if projects.is_empty() {
            return Err(Error::Missing);
        }
        Ok(Self { root, projects })
    }

    pub fn projects(&self) -> &[Project] {
        &self.projects
    }

    pub fn inspect(&self, name: &str) -> Result<Board> {
        let project = exact(self.projects.iter().filter(|p| p.name == name))?;
        self.load(project, &self.files()?)
    }

    pub fn list(&self, names: &[String]) -> Result<Vec<Board>> {
        let mut seen = HashSet::new();
        let projects = if names.is_empty() {
            self.projects.iter().collect()
        } else {
            names
                .iter()
                .filter(|n| seen.insert(*n))
                .map(|name| exact(self.projects.iter().filter(|p| p.name == *name)))
                .collect::<Result<Vec<_>>>()?
        };
        let files = self.files()?;
        projects.into_iter().map(|p| self.load(p, &files)).collect()
    }

    fn files(&self) -> Result<HashSet<PathBuf>> {
        let folder = self.root.join("projects");
        if !fs::symlink_metadata(&folder)
            .map_err(|_| Error::Database)?
            .is_dir()
        {
            return Err(Error::Invalid);
        }
        // An ordinary open can alias distinct IDs on case-insensitive volumes.
        fs::read_dir(folder)
            .map_err(|_| Error::Database)?
            .map(|entry| entry.map(|e| e.path()).map_err(|_| Error::Database))
            .collect()
    }

    pub fn inventory(&self, name: &str) -> Result<Vec<Lane>> {
        let project = exact(self.projects.iter().filter(|p| p.name == name))?;
        self.lanes(project, &self.files()?, true)
    }

    fn load(&self, project: &Project, files: &HashSet<PathBuf>) -> Result<Board> {
        let columns = self
            .lanes(project, files, false)?
            .into_iter()
            .map(|l| l.column)
            .collect();
        Ok(Board {
            project: project.clone(),
            columns,
        })
    }

    pub(crate) fn snapshot<T>(
        &self,
        project: &Project,
        query: impl FnOnce(&Connection) -> Result<T>,
    ) -> Result<T> {
        let path = self
            .root
            .join("projects")
            .join(format!("{}.db", project.id));
        if !self.files()?.contains(&path) {
            return Err(Error::Database);
        }
        read(&path, query)
    }

    fn lanes(
        &self,
        project: &Project,
        files: &HashSet<PathBuf>,
        inventory: bool,
    ) -> Result<Vec<Lane>> {
        let path = self
            .root
            .join("projects")
            .join(format!("{}.db", project.id));
        if !files.contains(&path) {
            return Err(Error::Database);
        }
        read(&path, |db| columns(db, inventory))
    }
}

pub struct Lane {
    pub role: Option<String>,
    pub column: Column,
}

fn identity(row: &Row<'_>, index: usize) -> Result<String> {
    let s: String = row.get(index).map_err(|_| Error::Schema)?;
    if s.is_empty() || s.contains('\0') {
        return Err(Error::Invalid);
    }
    Ok(s)
}

fn flag(row: &Row<'_>, index: usize) -> Result<bool> {
    match row.get::<_, i64>(index).map_err(|_| Error::Schema)? {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(Error::Invalid),
    }
}

fn columns(db: &Connection, inventory: bool) -> Result<Vec<Lane>> {
    schema(
        db,
        "swimlanes",
        &["id", "name", "role"],
        &[
            "auto_spawn",
            "handoff_context",
            "max_agents",
            "is_ghost",
            "is_archived",
            "position",
        ],
    )?;
    let mut stmt = db
        .prepare(
            "SELECT id, name, role, auto_spawn, handoff_context, max_agents,
                is_ghost, is_archived, position
         FROM swimlanes ORDER BY position, id COLLATE BINARY",
        )
        .map_err(|_| Error::Schema)?;
    let mut rows = stmt.query([]).map_err(|_| Error::Schema)?;
    let mut ids = HashSet::new();
    let mut result = Vec::new();
    while let Some(row) = rows.next().map_err(|_| Error::Schema)? {
        let id = identity(row, 0)?;
        if !ids.insert(id.clone()) {
            return Err(Error::Invalid);
        }
        let ghost = flag(row, 6)?;
        let archived = flag(row, 7)?;
        let role: Option<String> = row.get(2).map_err(|_| Error::Schema)?;
        let role = role.filter(|r| !r.is_empty());
        if ghost || archived || (!inventory && role.is_some()) {
            continue;
        }
        let _: i64 = row.get(8).map_err(|_| Error::Schema)?;
        let limit: Option<i64> = row.get(5).map_err(|_| Error::Schema)?;
        let max_agents = limit
            .map(|n| {
                u64::try_from(n)
                    .ok()
                    .and_then(NonZeroU64::new)
                    .ok_or(Error::Invalid)
            })
            .transpose()?;
        result.push(Lane {
            role,
            column: Column {
                id,
                name: identity(row, 1)?,
                settings: Settings {
                    auto_spawn: flag(row, 3)?,
                    handoff_context: flag(row, 4)?,
                    max_agents,
                },
            },
        });
    }
    Ok(result)
}

// Ruby fixtures use untyped columns. Always check dynamic types when decoding rows.
pub(crate) fn schema(
    db: &Connection,
    table: &str,
    texts: &[&str],
    integers: &[&str],
) -> Result<()> {
    // A user table named pragma_table_list can shadow the table-valued function.
    let pragma = match table {
        "tasks" => "PRAGMA main.table_list('tasks')",
        "health_observations" => "PRAGMA main.table_list('health_observations')",
        "projects" => "PRAGMA main.table_list('projects')",
        "swimlanes" => "PRAGMA main.table_list('swimlanes')",
        _ => return Err(Error::Schema),
    };
    let real: bool = db
        .query_row(pragma, [], |r| Ok(r.get::<_, String>("type")? == "table"))
        .map_err(|_| Error::Schema)?;
    if !real {
        return Err(Error::Schema);
    }
    let mut stmt = db
        .prepare("SELECT upper(type) FROM pragma_table_info(?) WHERE name=?")
        .map_err(|_| Error::Schema)?;
    for name in texts.iter().chain(integers) {
        let ty: String = stmt
            .query_row([table, *name], |r| r.get(0))
            .map_err(|_| Error::Schema)?;
        let compatible = if texts.contains(name) {
            ty == "TEXT"
        } else {
            matches!(ty.as_str(), "INT" | "INTEGER")
        };
        if !ty.is_empty() && !compatible {
            return Err(Error::Schema);
        }
    }
    Ok(())
}

pub(crate) fn fingerprint(path: &Path) -> Result<(u64, u64, u64, i64, i64)> {
    let m = fs::symlink_metadata(path).map_err(|_| Error::Database)?;
    if !m.is_file() || m.nlink() != 1 {
        return Err(Error::Invalid);
    }
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut sidecar = path.as_os_str().to_owned();
        sidecar.push(suffix);
        if !matches!(fs::symlink_metadata(sidecar), Err(e) if e.kind()==std::io::ErrorKind::NotFound)
        {
            return Err(Error::Snapshot);
        }
    }
    Ok((m.dev(), m.ino(), m.len(), m.ctime(), m.ctime_nsec()))
}

fn read<T>(path: &Path, query: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
    let before = fingerprint(path)?;
    // Escape URI metacharacters, including percent signs in user-supplied paths.
    let mut uri = String::from("file:");
    for b in path.as_os_str().as_encoded_bytes() {
        use std::fmt::Write;
        if *b == b'/' {
            uri.push('/');
        } else {
            write!(uri, "%{b:02X}").expect("string write");
        }
    }
    uri.push_str("?immutable=1");
    let db = Connection::open_with_flags(
        uri,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|_| Error::Database)?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON; PRAGMA temp_store=MEMORY;")
        .map_err(|_| Error::Database)?;
    let result = query(&db)?;
    if before != fingerprint(path)? {
        return Err(Error::Snapshot);
    }
    Ok(result)
}
