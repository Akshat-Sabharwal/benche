use crate::tree::{Entry, Manifest};
use anyhow::ensure;
use serde::{Deserialize, Serialize};
use serde_yaml_ng::Value;
use std::{
    collections::BTreeSet,
    fs::OpenOptions,
    io::{BufRead, BufReader},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

#[derive(Debug, Serialize)]
pub struct WorkspaceDetails {
    #[serde(flatten)]
    pub info: crate::store::InstanceInfo,
    pub files: Vec<FileInfo>,
    pub infrastructure: InfrastructureInfo,
    pub history: Vec<SessionEvent>,
    pub description: Option<String>,
}
#[derive(Debug, Serialize)]
pub struct FileInfo {
    pub path: String,
    pub kind: String,
    pub state: String,
    pub size: Option<u64>,
    pub target: Option<String>,
}
#[derive(Debug, Serialize)]
pub struct InfrastructureInfo {
    pub compose_file: Option<String>,
    pub services: Vec<ServiceInfo>,
    pub volumes: Vec<String>,
    pub networks: Vec<String>,
    pub error: Option<String>,
}
#[derive(Debug, Serialize)]
pub struct ServiceInfo {
    pub name: String,
    pub image: Option<String>,
    pub build: Option<String>,
    pub ports: Vec<String>,
    pub depends_on: Vec<String>,
    pub volumes: Vec<String>,
    pub networks: Vec<String>,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct SessionEvent {
    pub timestamp: u64,
    pub event: String,
    pub detail: String,
}

pub(crate) fn file_details(
    baseline: &Manifest,
    effective: &Manifest,
    source_baseline: &Manifest,
    observed: Option<&Manifest>,
) -> Vec<FileInfo> {
    source_baseline
        .keys()
        .chain(effective.keys())
        .chain(observed.into_iter().flat_map(|manifest| manifest.keys()))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|path| {
            let old = baseline.get(path);
            let new = effective.get(path);
            let excluded = if new.is_none() && old.is_none() {
                observed
                    .and_then(|manifest| manifest.get(path))
                    .or_else(|| source_baseline.get(path))
            } else {
                None
            };
            let state = match (old, new, excluded) {
                (_, _, Some(_)) => "excluded",
                (None, Some(_), None) => "added",
                (Some(_), None, None) => "deleted",
                (Some(a), Some(b), None) if a == b => "inherited",
                _ => "modified",
            };
            let (kind, size, target) = match new.or(excluded).or(old).unwrap() {
                Entry::Directory { .. } => ("directory", None, None),
                Entry::File { size, .. } => ("file", Some(*size), None),
                Entry::Symlink { target } => (
                    "symlink",
                    None,
                    Some(String::from_utf8_lossy(target).into_owned()),
                ),
            };
            FileInfo {
                path: path.clone(),
                kind: kind.into(),
                state: state.into(),
                size,
                target,
            }
        })
        .collect()
}
fn field<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    v.as_mapping()?.get(Value::String(key.into()))
}
fn scalar(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}
fn names(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Sequence(s)) => s.iter().filter_map(scalar).collect(),
        Some(Value::Mapping(m)) => m.keys().filter_map(scalar).collect(),
        _ => vec![],
    }
}
fn ports(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Sequence(s)) => s
            .iter()
            .filter_map(|v| {
                scalar(v).or_else(|| {
                    let target = field(v, "target").and_then(scalar)?;
                    let published = field(v, "published").and_then(scalar);
                    let host = field(v, "host_ip").and_then(scalar);
                    let protocol = field(v, "protocol").and_then(scalar);
                    let mut p = match published {
                        Some(p) => format!("{p}:{target}"),
                        None => target,
                    };
                    if let Some(h) = host {
                        p = format!("{h}:{p}");
                    }
                    if let Some(proto) = protocol {
                        p.push('/');
                        p.push_str(&proto);
                    }
                    Some(p)
                })
            })
            .collect(),
        _ => vec![],
    }
}

fn mounts(value: Option<&Value>) -> Vec<String> {
    let Some(Value::Sequence(entries)) = value else {
        return names(value);
    };
    entries
        .iter()
        .filter_map(|entry| {
            scalar(entry).or_else(|| {
                let target = field(entry, "target").and_then(scalar)?;
                let source = field(entry, "source").and_then(scalar);
                let mut mount =
                    source.map_or(target.clone(), |source| format!("{source}:{target}"));
                if field(entry, "read_only").and_then(Value::as_bool) == Some(true) {
                    mount.push_str(":ro");
                }
                Some(mount)
            })
        })
        .collect()
}
pub(crate) fn infrastructure(
    compose_file: Option<String>,
    yaml: Option<anyhow::Result<String>>,
) -> InfrastructureInfo {
    let mut result = InfrastructureInfo {
        compose_file,
        services: vec![],
        volumes: vec![],
        networks: vec![],
        error: None,
    };
    let Some(yaml) = yaml else { return result };
    let value: Value = match yaml.and_then(|s| serde_yaml_ng::from_str(&s).map_err(Into::into)) {
        Ok(v) => v,
        Err(e) => {
            result.error = Some(e.to_string());
            return result;
        }
    };
    result.volumes = names(field(&value, "volumes"));
    result.networks = names(field(&value, "networks"));
    if let Some(services) = field(&value, "services").and_then(Value::as_mapping) {
        for (name, svc) in services {
            if let Some(name) = scalar(name) {
                result.services.push(ServiceInfo {
                    name,
                    image: field(svc, "image").and_then(scalar),
                    build: field(svc, "build")
                        .and_then(|v| scalar(v).or_else(|| field(v, "context").and_then(scalar))),
                    ports: ports(field(svc, "ports")),
                    depends_on: names(field(svc, "depends_on")),
                    volumes: mounts(field(svc, "volumes")),
                    networks: names(field(svc, "networks")),
                });
            }
        }
    }
    result
}
pub(crate) fn history(path: &Path) -> anyhow::Result<Vec<SessionEvent>> {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(e.into()),
    };
    ensure!(
        file.metadata()?.is_file(),
        "session history must be a regular file"
    );
    let mut reader = BufReader::new(file);
    let mut line = Vec::new();
    let mut events = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        if line.last() != Some(&b'\n') {
            break;
        }
        // A crash may leave an incomplete record before later valid events.
        // History is informational and must not block inspection of saved files.
        let Ok(event) = serde_json::from_slice::<SessionEvent>(&line) else {
            continue;
        };
        events.push(event);
    }
    Ok(events)
}
