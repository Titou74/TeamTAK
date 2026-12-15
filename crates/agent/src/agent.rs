//! The agent itself: one report, and five actions. That list is closed. No request can
//! name a command, a path, a container or an image: a restart and an image update name one
//! of this stack's services, and everything else takes no target at all.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use serde_json::Value;
use time::OffsetDateTime;

use crate::docker::{self, Docker, DockerError};
use crate::host::{self, HostPaths};
use crate::logs;
use crate::parse::{self, CpuTimes};
use crate::report::*;
use crate::usage::{self, CpuReading};

/// The agent's own service. What it mounts is the machine's and the other services': none
/// of it is its data.
const AGENT_SERVICE: &str = "agent";

/// How long a reading of the package state is reused. It takes a second or two of CPU and
/// changes at most a few times a day.
const UPDATES_TTL: Duration = Duration::from_secs(30 * 60);

#[derive(Debug, Clone)]
pub struct AgentConfig {
    /// Shared with the platform; every request must carry it.
    pub token: String,
    /// Name of the Compose project: the only containers the agent looks at or touches.
    pub project: String,
    /// The repository, mounted read-only (deploy/data/tak and deploy/backups excepted).
    pub repo_dir: PathBuf,
    pub backup_dir: PathBuf,
    pub host: HostPaths,
}

impl AgentConfig {
    pub fn deploy_dir(&self) -> PathBuf {
        self.repo_dir.join("deploy")
    }

    fn tak_logs_dir(&self) -> PathBuf {
        self.deploy_dir().join("data/tak/logs")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionError {
    /// The service is not one the agent may restart.
    NotAllowed,
    /// The stack has no container for it.
    NotFound,
    /// Another action is running.
    Busy,
    Failed(String),
}

impl From<DockerError> for ActionError {
    fn from(e: DockerError) -> Self {
        ActionError::Failed(e.to_string())
    }
}

pub struct Agent {
    pub config: AgentConfig,
    docker: Arc<dyn Docker>,
    cpu: Mutex<Option<CpuTimes>>,
    /// Processor time of each running container at the previous report.
    container_cpu: Mutex<HashMap<String, CpuReading>>,
    updates: Mutex<Option<(Instant, UpdatesReport)>>,
    updates_refreshing: AtomicBool,
    /// Restart, image update, backup and certificate hand-over never run two at a time.
    action: tokio::sync::Mutex<()>,
    backup_running: AtomicBool,
}

fn stamp(at: OffsetDateTime) -> String {
    format!("{:04}{:02}{:02}T{:02}{:02}{:02}Z", at.year(), at.month() as u8, at.day(), at.hour(), at.minute(), at.second())
}

fn rfc3339(at: SystemTime) -> Option<String> {
    OffsetDateTime::from(at).format(&time::format_description::well_known::Rfc3339).ok()
}

/// Last lines of a script's output, for the error shown to the administrator.
fn tail(output: &str, lines: usize) -> String {
    let all: Vec<&str> = output.lines().filter(|l| !l.trim().is_empty()).collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

/// `key=value` pairs of the line a script ends with (`BACKUP_RESULT file=… size=…`).
fn result_line<'a>(output: &'a str, marker: &str) -> Option<Vec<(&'a str, &'a str)>> {
    let line = output.lines().rev().find_map(|l| l.strip_prefix(marker))?;
    Some(line.split_whitespace().filter_map(|pair| pair.split_once('=')).collect())
}

impl Agent {
    pub fn new(config: AgentConfig, docker: Arc<dyn Docker>) -> Self {
        Self {
            config,
            docker,
            cpu: Mutex::new(None),
            container_cpu: Mutex::new(HashMap::new()),
            updates: Mutex::new(None),
            updates_refreshing: AtomicBool::new(false),
            action: tokio::sync::Mutex::new(()),
            backup_running: AtomicBool::new(false),
        }
    }

    fn env_text(&self) -> String {
        std::fs::read_to_string(self.config.deploy_dir().join(".env")).unwrap_or_default()
    }

    // --------------------------------------------------------------------------- report

    /// Reads the package state now and remembers it.
    pub async fn refresh_updates(&self) {
        let os = std::fs::read_to_string(self.config.host.root.join("etc/os-release")).map(|t| parse::os_release(&t)).unwrap_or_default();
        let report = match host::distribution_for(&os) {
            Some(distribution) => distribution.updates(&self.config.host.root).await,
            None => UpdatesReport::default(),
        };
        *self.updates.lock().unwrap() = Some((Instant::now(), report));
    }

    /// The package state last read; a new reading is started in the background when it is
    /// old, so a report never waits for the package manager.
    fn updates(self: &Arc<Self>) -> UpdatesReport {
        let cached = self.updates.lock().unwrap().clone();
        let stale = cached.as_ref().is_none_or(|(at, _)| at.elapsed() > UPDATES_TTL);
        if stale && !self.updates_refreshing.swap(true, Ordering::SeqCst) {
            let agent = self.clone();
            tokio::spawn(async move {
                agent.refresh_updates().await;
                agent.updates_refreshing.store(false, Ordering::SeqCst);
            });
        }
        cached.map(|(_, report)| report).unwrap_or_else(|| UpdatesReport { error: Some("first check in progress".into()), ..Default::default() })
    }

    fn backups(&self) -> BackupsReport {
        let mut report = BackupsReport { running: self.backup_running.load(Ordering::SeqCst), ..Default::default() };
        let entries = match std::fs::read_dir(&self.config.backup_dir) {
            Ok(entries) => entries,
            Err(e) => {
                report.error = Some(format!("backup folder: {e}"));
                return report;
            }
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(encrypted) = parse::backup_file(&name) else { continue };
            let Ok(metadata) = entry.metadata() else { continue };
            if !metadata.is_file() {
                continue;
            }
            report.total_bytes += metadata.len();
            report.files.push(BackupFile { name, size_bytes: metadata.len(), modified_at: metadata.modified().ok().and_then(rfc3339), encrypted });
        }
        // The name carries the date: newest first.
        report.files.sort_by(|a, b| b.name.cmp(&a.name));
        report
    }

    fn letsencrypt(&self, env: &str) -> LetsEncryptReport {
        let enabled = parse::env_value(env, "TAK_ENROLL_LETSENCRYPT").as_deref() == Some("true");
        let host = parse::env_value(env, "PUBLIC_HOST").unwrap_or_default();
        let data = self.config.deploy_dir().join("data");
        let certificate = find_caddy_certificate(&data.join("caddy/data/caddy/certificates"), &host);
        let keystore = data.join("tak/certs/letsencrypt.jks");
        let newer_than_certificate = |jks: &Path, crt: &Path| {
            let modified = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
            matches!((modified(jks), modified(crt)), (Some(j), Some(c)) if j >= c)
        };
        LetsEncryptReport {
            enabled,
            certificate_found: certificate.is_some(),
            handed_over: certificate.as_deref().is_some_and(|crt| newer_than_certificate(&keystore, crt)),
        }
    }

    async fn tak(&self, env: &str, containers: &[ContainerReport]) -> TakReport {
        let mut report = TakReport {
            installed_version: parse::env_value(env, "TAK_VERSION").unwrap_or_default(),
            logs_bytes: logs::folder_size(&self.config.tak_logs_dir()),
            ..Default::default()
        };
        if let Ok(entries) = std::fs::read_dir(&self.config.repo_dir) {
            report.zip_versions = entries.flatten().filter_map(|e| parse::zip_version(&e.file_name().to_string_lossy())).collect();
            report.zip_versions.sort();
        }
        match containers.iter().find(|c| c.service == "takserver" && c.state == "running") {
            None => report.processes_error = Some("the takserver container is not running".into()),
            Some(container) => match self.docker.run(&["top", &container.name, "-eo", "pid,args"], None, Duration::from_secs(10)).await {
                Ok(output) => report.processes = parse::tak_processes(&output),
                Err(e) => report.processes_error = Some(e.to_string()),
            },
        }
        report
    }

    pub async fn report(self: &Arc<Self>) -> Report {
        let env = self.env_text();
        let mode = parse::env_value(&env, "MODE").unwrap_or_default();
        let deploy = self.config.deploy_dir();
        let places = [
            ("root", self.config.host.root.join("etc")),
            ("docker", self.config.host.root.join("var/lib/docker")),
            ("data", deploy.join("data")),
            ("backups", self.config.backup_dir.clone()),
        ];
        let previous = *self.cpu.lock().unwrap();
        let (mut host, cpu_times) = host::collect(&self.config.host, &places, previous).await;
        *self.cpu.lock().unwrap() = cpu_times;
        host.updates = self.updates();

        let mut expected: Vec<String> = CORE_SERVICES.iter().map(|s| s.to_string()).collect();
        if mode == "local" {
            expected.extend(LOCAL_SERVICES.iter().map(|s| s.to_string()));
        }
        if parse::env_value(&env, "VIDEO").is_some_and(|v| parse::is_on(&v)) {
            expected.extend(VIDEO_SERVICES.iter().map(|s| s.to_string()));
        }
        if parse::env_value(&env, "CLOUDTAK").is_some_and(|v| parse::is_on(&v)) {
            expected.extend(CLOUDTAK_SERVICES.iter().map(|s| s.to_string()));
        }
        let containers = match docker::project_containers(self.docker.as_ref(), &self.config.project).await {
            Ok(described) => {
                let mut containers = docker::describe(self.docker.as_ref(), &described).await;
                self.measure(&described, &mut containers, host.cpu.cores).await;
                ContainersReport { expected, containers, error: None }
            }
            Err(e) => ContainersReport { expected, containers: Vec::new(), error: Some(e.to_string()) },
        };
        let tak = self.tak(&env, &containers.containers).await;
        Report {
            agent_version: env!("CARGO_PKG_VERSION").to_string(),
            generated_at: OffsetDateTime::now_utc(),
            mode,
            host,
            containers,
            tak,
            backups: self.backups(),
            letsencrypt: self.letsencrypt(&env),
        }
    }

    /// Fills in what each container uses: processor time and memory from its control
    /// group, disk from the size of its data. `described` is what `docker inspect` said of
    /// the same containers.
    async fn measure(&self, described: &[Value], containers: &mut [ContainerReport], cores: Option<u32>) {
        let cgroup = self.config.host.cgroup();
        let seen: Vec<(ContainerReport, &Value)> = described.iter().filter_map(|item| Some((parse::container(item)?, item))).collect();

        // A running container's processor time is kept under its identifier and start: a
        // restart sets the counter back to zero.
        let running: Vec<(String, String, String)> = seen
            .iter()
            .filter(|(c, _)| c.state == "running")
            .filter_map(|(c, item)| {
                let id = parse::container_id(item)?;
                Some((c.name.clone(), format!("{id}@{}", c.started_at.as_deref().unwrap_or_default()), id.to_string()))
            })
            .collect();
        let keys: Vec<(String, String)> = running.iter().map(|(_, key, id)| (key.clone(), id.clone())).collect();
        let mut before = self.container_cpu.lock().unwrap().clone();
        let mut now = usage::read_cpu(&cgroup, &keys);
        // A container seen for the first time is read again a moment later, like the machine.
        if now.keys().any(|key| !before.contains_key(key)) {
            for (key, reading) in &now {
                before.entry(key.clone()).or_insert(*reading);
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
            now = usage::read_cpu(&cgroup, &keys);
        }
        // Only the containers running now are remembered.
        *self.container_cpu.lock().unwrap() = now.clone();

        // The size of each service's data, walked away from the async threads.
        let own_mounts = seen.iter().find(|(c, _)| c.service == AGENT_SERVICE).map(|(_, item)| parse::mounts(item)).unwrap_or_default();
        let data_dir = self.config.deploy_dir().join("data");
        let to_size: Vec<(String, Vec<PathBuf>)> = seen
            .iter()
            .filter(|(c, _)| c.service != AGENT_SERVICE)
            .filter_map(|(c, item)| Some((c.name.clone(), usage::data_paths(&parse::mounts(item), &own_mounts, &data_dir)?)))
            .filter(|(_, paths)| !paths.is_empty())
            .collect();
        let sizes: HashMap<String, u64> = tokio::task::spawn_blocking(move || {
            to_size
                .into_iter()
                .filter_map(|(name, paths)| Some((name, paths.iter().map(|p| usage::disk_size(p, usage::DISK_WALK_LIMIT)).sum::<Option<u64>>()?)))
                .collect()
        })
        .await
        .unwrap_or_default();

        for container in containers.iter_mut() {
            let found = running.iter().find(|(name, _, _)| *name == container.name);
            container.cpu_percent = found.and_then(|(_, key, _)| match (before.get(key), now.get(key), cores) {
                (Some(before), Some(after), Some(cores)) => usage::cpu_share(*before, *after, cores),
                _ => None,
            });
            container.memory_bytes = found.and_then(|(_, _, id)| usage::memory_bytes(&cgroup, id));
            container.disk_bytes = sizes.get(&container.name).copied();
        }
    }

    // --------------------------------------------------------------------------- actions

    /// Restarts one service of this stack.
    pub async fn restart(&self, service: &str) -> Result<RestartResult, ActionError> {
        // The name is compared with a fixed list before anything is asked of Docker, and
        // Docker is then given the container's identifier, never the name received.
        if !RESTARTABLE_SERVICES.contains(&service) {
            return Err(ActionError::NotAllowed);
        }
        let _guard = self.action.try_lock().map_err(|_| ActionError::Busy)?;
        let id = docker::service_container(self.docker.as_ref(), &self.config.project, service).await?.ok_or(ActionError::NotFound)?;
        tracing::info!(service, container = %id, "restarting a service");
        self.docker.run(&["restart", "--time", "30", &id], None, Duration::from_secs(180)).await?;
        Ok(RestartResult { service: service.to_string(), container: id })
    }

    /// The start of a `docker compose` command that acts on this stack from inside the
    /// agent's container: the project, and the Compose files and deploy/.env where the
    /// repository is mounted. Relative paths (`./data/…`) are resolved against the folder of
    /// the machine, which `described`, a container of the stack, carries: Docker is the one
    /// that mounts them, and it knows nothing of where the agent sees the repository.
    fn compose_command(&self, described: &Value) -> Result<Vec<String>, ActionError> {
        let machine_dir = parse::compose_working_dir(described)
            .filter(|dir| dir.starts_with('/') && !dir.chars().any(char::is_control))
            .ok_or_else(|| ActionError::Failed("the container does not say which folder of the machine Compose created it from".into()))?;
        let files = parse::compose_files(&self.env_text()).ok_or_else(|| ActionError::Failed("COMPOSE_FILE of deploy/.env names a file outside deploy/".into()))?;
        let deploy = self.config.deploy_dir();
        let mut command: Vec<String> = ["compose", "--project-name", self.config.project.as_str(), "--project-directory", machine_dir].map(str::to_string).into();
        command.extend(["--env-file".to_string(), deploy.join(".env").display().to_string()]);
        for file in files {
            command.extend(["--file".to_string(), deploy.join(file).display().to_string()]);
        }
        Ok(command)
    }

    async fn compose(&self, command: &[String], action: &[&str], timeout: Duration) -> Result<String, ActionError> {
        let args: Vec<&str> = command.iter().map(String::as_str).chain(action.iter().copied()).collect();
        self.docker.run(&args, None, timeout).await.map_err(|e| match e {
            // Compose prints its progress before the reason: the end is what matters.
            DockerError::Failed(message) => ActionError::Failed(tail(&message, 8)),
            unavailable => unavailable.into(),
        })
    }

    /// Moves one service to the image its registry now serves under the tag the Compose
    /// file names: `docker compose pull` then `up` for that service alone, as an
    /// administrator would over SSH. The data of the service stays where it is. When the
    /// registry serves nothing newer, the container is left as it is.
    pub async fn update_image(&self, service: &str) -> Result<UpdateResult, ActionError> {
        // As for a restart: a fixed list first, and Compose is given the name from that
        // list. Which image to pull is the Compose file's business, never the request's.
        let Some(service) = UPDATABLE_SERVICES.iter().copied().find(|known| *known == service) else {
            return Err(ActionError::NotAllowed);
        };
        let _guard = self.action.try_lock().map_err(|_| ActionError::Busy)?;
        let docker = self.docker.as_ref();
        let containers = docker::project_containers(docker, &self.config.project).await?;
        let (described, container) = containers
            .iter()
            .filter_map(|item| Some((item, parse::container(item)?)))
            .find(|(_, container)| container.service == service)
            .ok_or(ActionError::NotFound)?;
        let command = self.compose_command(described)?;
        let unchanged = UpdateResult { service: service.to_string(), image: container.image.clone(), updated: false };

        tracing::info!(service, image = %container.image, "pulling the image of a service");
        self.compose(&command, &["pull", "--quiet", service], Duration::from_secs(15 * 60)).await?;
        let pulled = docker::image_id(docker, &container.image).await?;
        if pulled.is_some_and(|id| id == container.image_id) {
            tracing::info!(service, "the registry serves the image the service already runs");
            return Ok(unchanged);
        }
        // `--wait`: back when the new container runs, and is healthy when it says so.
        tracing::info!(service, "re-creating a service from its new image");
        let up = ["up", "--detach", "--no-deps", "--no-build", "--wait", "--wait-timeout", "300", service];
        self.compose(&command, &up, Duration::from_secs(6 * 60)).await?;
        docker::remove_unnamed_image(docker, &container.image_id).await;
        Ok(UpdateResult { updated: true, ..unchanged })
    }

    async fn script(&self, name: &str, envs: &[(&str, String)], timeout: Duration) -> Result<(bool, String), ActionError> {
        let deploy = self.config.deploy_dir();
        let path = deploy.join("scripts").join(name);
        if !path.is_file() {
            return Err(ActionError::Failed(format!("{} is missing", path.display())));
        }
        let mut command = tokio::process::Command::new("bash");
        command
            .arg(&path)
            .env("TM_DEPLOY_DIR", &deploy)
            .env("TM_COMPOSE_PROJECT", &self.config.project)
            .envs(envs.iter().map(|(k, v)| (*k, v.as_str())))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        let child = command.spawn().map_err(|e| ActionError::Failed(format!("starting {name}: {e}")))?;
        let output = tokio::time::timeout(timeout, child.wait_with_output())
            .await
            .map_err(|_| ActionError::Failed(format!("{name} did not finish in {} minutes", timeout.as_secs() / 60)))?
            .map_err(|e| ActionError::Failed(e.to_string()))?;
        let text = format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
        Ok((output.status.success(), text))
    }

    /// Writes a backup archive with deploy/scripts/backup.sh.
    pub async fn backup(&self, request: BackupRequest) -> Result<BackupResult, ActionError> {
        let _guard = self.action.try_lock().map_err(|_| ActionError::Busy)?;
        self.backup_running.store(true, Ordering::SeqCst);
        let started = Instant::now();
        let passphrase = request.passphrase.unwrap_or_default();
        let envs = [
            ("BACKUP_DIR", self.config.backup_dir.display().to_string()),
            ("BACKUP_KEEP", request.keep.unwrap_or(14).clamp(1, 1000).to_string()),
            // In the environment of the script, never on a command line.
            ("BACKUP_PASSPHRASE", passphrase.clone()),
        ];
        let outcome = self.script("backup.sh", &envs, Duration::from_secs(30 * 60)).await;
        self.backup_running.store(false, Ordering::SeqCst);
        let (ok, output) = outcome?;
        let duration_seconds = started.elapsed().as_secs();
        let fields = result_line(&output, "BACKUP_RESULT ");
        let field = |name: &str| fields.as_ref().and_then(|f| f.iter().find(|(k, _)| *k == name)).map(|(_, v)| *v);
        match (ok, field("file")) {
            (true, Some(file)) if parse::backup_file(file).is_some() => {
                tracing::info!(file, duration_seconds, "backup written");
                Ok(BackupResult {
                    ok: true,
                    file: Some(file.to_string()),
                    size_bytes: field("size").and_then(|s| s.parse().ok()),
                    encrypted: field("encrypted") == Some("1"),
                    duration_seconds,
                    pruned: field("pruned").and_then(|s| s.parse().ok()).unwrap_or(0),
                    error: None,
                })
            }
            _ => {
                let mut error = tail(&output, 8);
                if !passphrase.is_empty() {
                    error = error.replace(&passphrase, "***");
                }
                tracing::error!(error = %error, "backup failed");
                Ok(BackupResult { ok: false, duration_seconds, encrypted: !passphrase.is_empty(), error: Some(error), ..Default::default() })
            }
        }
    }

    /// Hands Caddy's Let's Encrypt certificate to TAK Server's enrollment port, with
    /// deploy/scripts/sync-letsencrypt.sh. TAK Server is restarted only when the certificate
    /// changed.
    pub async fn letsencrypt_sync(&self) -> Result<LetsEncryptResult, ActionError> {
        let _guard = self.action.try_lock().map_err(|_| ActionError::Busy)?;
        let (ok, output) = self.script("sync-letsencrypt.sh", &[], Duration::from_secs(15 * 60)).await?;
        let outcome = result_line(&output, "LETSENCRYPT_RESULT ").and_then(|f| f.iter().find(|(k, _)| *k == "outcome").map(|(_, v)| v.to_string()));
        match (ok, outcome) {
            (true, Some(outcome)) if outcome == "unchanged" || outcome == "updated" => Ok(LetsEncryptResult { outcome, error: None }),
            _ => Ok(LetsEncryptResult { outcome: "failed".into(), error: Some(tail(&output, 8)) }),
        }
    }

    /// Deletes old rolled logs of TAK Server and cuts the live ones that grew too large.
    pub async fn rotate_logs(&self, request: RotateRequest) -> Result<RotateResult, ActionError> {
        let dir = self.config.tak_logs_dir();
        let keep_days = request.keep_days.unwrap_or(logs::DEFAULT_KEEP_DAYS).clamp(1, 3650);
        let stamp = stamp(OffsetDateTime::now_utc());
        tokio::task::spawn_blocking(move || logs::rotate(&dir, keep_days, logs::LIVE_LIMIT_BYTES, &stamp))
            .await
            .map_err(|e| ActionError::Failed(e.to_string()))?
            .map_err(|e| ActionError::Failed(format!("TAK Server logs: {e}")))
    }
}

/// Caddy stores a certificate as `<certificates>/<issuer directory>/<host>/<host>.crt`.
fn find_caddy_certificate(certificates: &Path, host: &str) -> Option<PathBuf> {
    // The host comes from deploy/.env; it must still be a plain name to be used in a path.
    if host.is_empty() || !host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') {
        return None;
    }
    std::fs::read_dir(certificates)
        .ok()?
        .flatten()
        .map(|issuer| issuer.path().join(host).join(format!("{host}.crt")))
        .find(|candidate| candidate.is_file())
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::docker::fake::*;

    pub fn test_agent(docker: Arc<FakeDocker>, tag: &str) -> (Arc<Agent>, PathBuf) {
        let root = std::env::temp_dir().join(format!("tm-agent-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("repo/deploy/data/tak/logs")).unwrap();
        std::fs::create_dir_all(root.join("repo/deploy/backups")).unwrap();
        std::fs::create_dir_all(root.join("host/etc")).unwrap();
        std::fs::write(root.join("repo/deploy/.env"), "MODE=local\nPUBLIC_HOST=localhost\nTAK_VERSION=5.8-RELEASE-103\nAPP_SECRET=not-in-any-report\n").unwrap();
        let config = AgentConfig {
            token: "t".repeat(40),
            project: "teamtak".into(),
            repo_dir: root.join("repo"),
            backup_dir: root.join("repo/deploy/backups"),
            host: HostPaths { root: root.join("host"), proc: PathBuf::from("/proc") },
        };
        (Arc::new(Agent::new(config, docker)), root)
    }

    #[tokio::test]
    async fn a_restart_is_refused_for_anything_but_a_service_of_this_stack() {
        let docker = Arc::new(FakeDocker { leaky_filter: true, ..Default::default() });
        let (agent, root) = test_agent(docker.clone(), "refuse");
        for target in [
            "mapping-db-1",          // a container of another project
            "silicate-db",
            "agent",                 // itself
            "teamtak-caddy-1",   // a container name instead of a service
            FOREIGN_ID,              // an identifier
            "caddy; docker ps",
            "../caddy",
            "--all",
            "",
        ] {
            assert_eq!(agent.restart(target).await, Err(ActionError::NotAllowed), "{target:?}");
        }
        assert!(docker.calls().is_empty(), "Docker was not even asked: {:?}", docker.calls());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn the_video_server_is_expected_when_it_is_turned_on() {
        let docker = Arc::new(FakeDocker { leaky_filter: true, ..Default::default() });
        let (agent, root) = test_agent(docker.clone(), "video");
        std::fs::write(root.join("repo/deploy/.env"), "MODE=production\nVIDEO=on\n").unwrap();
        let report = agent.report().await;
        assert!(report.containers.expected.contains(&"mediamtx".to_string()));
        assert!(!report.containers.expected.contains(&"mailpit".to_string()));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn cloudtak_is_expected_when_it_is_installed() {
        let docker = Arc::new(FakeDocker { leaky_filter: true, ..Default::default() });
        let (agent, root) = test_agent(docker.clone(), "cloudtak");
        for (env, installed) in [("MODE=production\nCLOUDTAK=on\n", true), ("MODE=production\nCLOUDTAK=off\n", false), ("MODE=production\n", false)] {
            std::fs::write(root.join("repo/deploy/.env"), env).unwrap();
            let report = agent.report().await;
            for service in CLOUDTAK_SERVICES {
                assert_eq!(report.containers.expected.contains(&service.to_string()), installed, "{service} with {env:?}");
            }
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn a_restart_acts_on_the_container_of_this_project_only() {
        let docker = Arc::new(FakeDocker { leaky_filter: true, ..Default::default() });
        let (agent, root) = test_agent(docker.clone(), "restart");
        let done = agent.restart("caddy").await.unwrap();
        assert_eq!(done.container, CADDY_ID);
        assert_eq!(docker.actions(), vec![vec!["restart".to_string(), "--time".into(), "30".into(), CADDY_ID.to_string()]]);
        // An allowed service this stack does not run (the mail catcher in production).
        assert_eq!(agent.restart("mailpit").await, Err(ActionError::NotFound));
        assert_eq!(docker.actions().len(), 1, "nothing else was restarted");
        std::fs::remove_dir_all(root).unwrap();
    }

    /// What Compose was asked, without the arguments every call starts with.
    fn compose_actions(docker: &FakeDocker) -> Vec<String> {
        docker.actions().iter().filter(|call| call[0] == "compose").map(|call| call[call.iter().position(|a| a == "pull" || a == "up").unwrap()..].join(" ")).collect()
    }

    #[tokio::test]
    async fn an_image_update_is_refused_for_anything_but_a_service_pulled_from_a_registry() {
        let docker = Arc::new(FakeDocker { leaky_filter: true, ..Default::default() });
        let (agent, root) = test_agent(docker.clone(), "update-refuse");
        for target in [
            "app",                   // built on this machine: a release moves it, not a pull
            "agent",
            "takserver",
            "takserver-db",
            "openldap",              // pinned to one exact build
            "mapping-db-1",          // a container of another project
            "teamtak-caddy-1",       // a container name instead of a service
            FOREIGN_ID,
            "caddy:2.12-alpine",     // an image
            "caddy --pull always",
            "--all",
            "",
        ] {
            assert_eq!(agent.update_image(target).await, Err(ActionError::NotAllowed), "{target:?}");
        }
        assert!(docker.calls().is_empty(), "Docker was not even asked: {:?}", docker.calls());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn an_image_update_pulls_and_recreates_that_service_alone() {
        let docker = Arc::new(FakeDocker { leaky_filter: true, ..Default::default() });
        let (agent, root) = test_agent(docker.clone(), "update");
        std::fs::write(root.join("repo/deploy/.env"), "MODE=production\nCOMPOSE_FILE=docker-compose.yml:docker-compose.production.yml:data/docker-compose.ports.yml\n").unwrap();
        let done = agent.update_image("caddy").await.unwrap();
        assert_eq!(done, UpdateResult { service: "caddy".into(), image: "caddy:2.11-alpine".into(), updated: true });

        let deploy = root.join("repo/deploy").display().to_string();
        let calls = docker.actions();
        let expected_start: Vec<String> = [
            "compose", "--project-name", "teamtak",
            // Where the machine has the installation, not where the agent sees it.
            "--project-directory", "/srv/teamtak/deploy",
            "--env-file", &format!("{deploy}/.env"),
            "--file", &format!("{deploy}/docker-compose.yml"),
            "--file", &format!("{deploy}/docker-compose.production.yml"),
            "--file", &format!("{deploy}/data/docker-compose.ports.yml"),
        ]
        .map(str::to_string)
        .into();
        assert_eq!(calls[0][..expected_start.len()], expected_start[..]);
        assert_eq!(compose_actions(&docker), vec!["pull --quiet caddy", "up --detach --no-deps --no-build --wait --wait-timeout 300 caddy"]);
        assert_eq!(calls.last().unwrap(), &vec!["image".to_string(), "rm".into(), "sha256:caddy".into()], "the image it ran before, which nothing names any more");
        assert_eq!(calls.len(), 3, "nothing else: {calls:?}");

        // An allowed service this stack does not run (the mail catcher in production).
        assert_eq!(agent.update_image("mailpit").await, Err(ActionError::NotFound));
        assert_eq!(docker.actions().len(), 3);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn an_image_the_registry_did_not_change_leaves_the_service_running() {
        let docker = Arc::new(FakeDocker { nothing_newer: true, ..Default::default() });
        let (agent, root) = test_agent(docker.clone(), "update-same");
        let done = agent.update_image("caddy").await.unwrap();
        assert!(!done.updated);
        assert_eq!(compose_actions(&docker), vec!["pull --quiet caddy"], "pulled, found the same, not re-created");
        assert_eq!(docker.actions().len(), 1, "and no image removed");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn a_refused_pull_changes_nothing_and_says_why() {
        let docker = Arc::new(FakeDocker { pull_refused: true, ..Default::default() });
        let (agent, root) = test_agent(docker.clone(), "update-refused");
        let Err(ActionError::Failed(why)) = agent.update_image("caddy").await else { panic!("the update must fail") };
        assert!(why.contains("pull rate limit"), "{why}");
        assert_eq!(compose_actions(&docker), vec!["pull --quiet caddy"], "the service was not touched");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn the_previous_image_stays_while_another_name_points_to_it() {
        let docker = Arc::new(FakeDocker { old_image_named: true, ..Default::default() });
        let (agent, root) = test_agent(docker.clone(), "update-named");
        assert!(agent.update_image("caddy").await.unwrap().updated);
        assert!(!docker.actions().iter().any(|call| call[0] == "image"), "{:?}", docker.actions());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn compose_is_never_given_a_file_outside_the_installation() {
        let docker = Arc::new(FakeDocker::default());
        let (agent, root) = test_agent(docker.clone(), "update-files");
        for listed in ["docker-compose.yml:../other/docker-compose.yml", "/etc/passwd", "docker-compose.yml:--help", "a b.yml"] {
            std::fs::write(root.join("repo/deploy/.env"), format!("COMPOSE_FILE={listed}\n")).unwrap();
            assert!(matches!(agent.update_image("caddy").await, Err(ActionError::Failed(_))), "{listed}");
        }
        assert!(docker.actions().is_empty(), "{:?}", docker.actions());
        assert_eq!(parse::compose_files("MODE=local\n"), Some(vec!["docker-compose.yml".to_string()]), "Compose's own default");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn the_report_describes_this_stack_and_carries_no_secret() {
        let docker = Arc::new(FakeDocker { leaky_filter: true, ..Default::default() });
        let (agent, root) = test_agent(docker.clone(), "report");
        std::fs::write(root.join("repo/takserver-docker-hardened-5.9-RELEASE-7.zip"), "").unwrap();
        std::fs::write(root.join("repo/deploy/backups/teamtak-backup-20261119T031500Z.tar.gz.enc"), "12345").unwrap();
        std::fs::write(root.join("repo/deploy/backups/teamtak-backup-20261118T031500Z.tar.gz"), "123").unwrap();
        std::fs::write(root.join("repo/deploy/backups/unrelated.txt"), "x").unwrap();

        let report = agent.report().await;
        assert_eq!(report.mode, "local");
        let services: Vec<&str> = report.containers.containers.iter().map(|c| c.service.as_str()).collect();
        assert_eq!(services, vec!["caddy", "takserver"]);
        assert!(report.containers.containers.iter().all(|c| c.name.starts_with("teamtak-")), "nothing of the other project");
        assert!(report.containers.expected.contains(&"mailpit".to_string()), "local mode expects the mail catcher");
        assert!(!report.containers.expected.contains(&"mediamtx".to_string()), "no video server unless VIDEO=on");
        assert_eq!(report.tak.installed_version, "5.8-RELEASE-103");
        assert_eq!(report.tak.zip_versions, vec!["5.9-RELEASE-7".to_string()]);
        assert!(report.tak.processes.iter().any(|p| p.name == "api" && p.running));
        let names: Vec<&str> = report.backups.files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["teamtak-backup-20261119T031500Z.tar.gz.enc", "teamtak-backup-20261118T031500Z.tar.gz"],
            "newest first, and only the script's archives"
        );
        assert_eq!((report.backups.files[0].encrypted, report.backups.total_bytes), (true, 8));
        assert!(!report.letsencrypt.enabled);
        // Unknown distribution (no os-release in the fake host): nothing is claimed.
        assert_eq!((report.host.updates.manager.clone(), report.host.updates.pending), (None, None));

        let json = serde_json::to_string(&report).unwrap();
        assert!(!json.contains("not-in-any-report"), "the report must not leak deploy/.env");
        assert_eq!(serde_json::from_str::<Report>(&json).unwrap(), report, "the server reads back what the agent wrote");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn a_docker_that_does_not_answer_is_reported_as_such() {
        let docker = Arc::new(FakeDocker { down: true, ..Default::default() });
        let (agent, root) = test_agent(docker, "down");
        let report = agent.report().await;
        assert!(report.containers.error.is_some() && report.containers.containers.is_empty());
        assert!(report.tak.processes.is_empty() && report.tak.processes_error.is_some());
        assert!(matches!(agent.restart("caddy").await, Err(ActionError::Failed(_))));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn each_container_gets_its_processor_memory_and_disk() {
        const AGENT_ID: &str = "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";
        let (agent, root) = test_agent(Arc::new(FakeDocker::default()), "usage");
        // TAK Server's control group, where Docker's own driver puts it.
        let group = root.join("host/sys/fs/cgroup/docker").join(TAK_ID);
        std::fs::create_dir_all(&group).unwrap();
        std::fs::write(group.join("cpu.stat"), "usage_usec 1000000\n").unwrap();
        std::fs::write(group.join("memory.current"), "4000000\n").unwrap();
        std::fs::write(group.join("memory.stat"), "anon 3000000\ninactive_file 1000000\n").unwrap();
        std::fs::write(root.join("repo/deploy/data/tak/logs/takserver-messaging.log"), vec![b'x'; 50_000]).unwrap();
        // The repository is /srv/teamtak on the host; the agent sees it where the test put it.
        let repo = root.join("repo").display().to_string();
        let described = vec![
            serde_json::json!({"Id": TAK_ID, "Name": "/teamtak-takserver-1",
                "State": {"Status": "running", "StartedAt": "2026-11-20T08:00:00Z"},
                "Config": {"Labels": {"com.docker.compose.service": "takserver"}},
                "Mounts": [
                    {"Type": "bind", "Source": "/srv/teamtak/deploy/data/tak/logs", "Destination": "/opt/tak/logs"},
                    {"Type": "bind", "Source": "/srv/teamtak/deploy/takserver/entrypoint.sh", "Destination": "/opt/teamtak/entrypoint.sh"}]}),
            serde_json::json!({"Id": CADDY_ID, "Name": "/teamtak-caddy-1", "State": {"Status": "exited"},
                "Config": {"Labels": {"com.docker.compose.service": "caddy"}}, "Mounts": []}),
            serde_json::json!({"Id": AGENT_ID, "Name": "/teamtak-agent-1", "State": {"Status": "running"},
                "Config": {"Labels": {"com.docker.compose.service": "agent"}},
                "Mounts": [
                    {"Type": "bind", "Source": "/srv/teamtak", "Destination": repo},
                    {"Type": "bind", "Source": "/srv/teamtak/deploy/data/tak", "Destination": format!("{repo}/deploy/data/tak")}]}),
        ];
        let mut containers: Vec<ContainerReport> = described.iter().filter_map(parse::container).collect();
        let find = |containers: &[ContainerReport], service: &str| containers.iter().find(|c| c.service == service).cloned().unwrap();

        agent.measure(&described, &mut containers, Some(4)).await;
        let tak = find(&containers, "takserver");
        assert_eq!(tak.memory_bytes, Some(3_000_000), "the cache the kernel can take back is left out");
        assert_eq!(tak.cpu_percent, Some(0.0), "first sight: read twice a moment apart, nothing used in between");
        assert!(tak.disk_bytes.is_some_and(|b| b >= 50_000), "its logs, not the script it mounts: {:?}", tak.disk_bytes);
        let caddy = find(&containers, "caddy");
        assert_eq!((caddy.cpu_percent, caddy.memory_bytes, caddy.disk_bytes), (None, None, None), "stopped, and no data of its own");
        assert_eq!(find(&containers, "agent").disk_bytes, None, "what the agent mounts is not its data");

        // At the next report it has worked: its share is counted from the previous reading.
        std::fs::write(group.join("cpu.stat"), "usage_usec 1300000\n").unwrap();
        agent.measure(&described, &mut containers, Some(4)).await;
        assert!(find(&containers, "takserver").cpu_percent.is_some_and(|p| p > 0.0 && p <= 100.0));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn script_results_are_read_from_their_last_line() {
        let output = "dumping…\nBACKUP_RESULT file=old size=1\nmore\nBACKUP_RESULT file=teamtak-backup-20261119T031500Z.tar.gz size=4096 encrypted=0 pruned=2\n";
        let fields = result_line(output, "BACKUP_RESULT ").unwrap();
        assert_eq!(fields[0], ("file", "teamtak-backup-20261119T031500Z.tar.gz"));
        assert_eq!(fields[3], ("pruned", "2"));
        assert!(result_line("nothing here", "BACKUP_RESULT ").is_none());
        assert_eq!(tail("a\n\nb\nc\n", 2), "b\nc");
    }

    #[test]
    fn the_caddy_certificate_is_looked_up_for_a_plain_host_name_only() {
        let root = std::env::temp_dir().join(format!("tm-agent-le-{}", std::process::id()));
        let dir = root.join("acme-v02.api.letsencrypt.org-directory/tak.example.org");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("tak.example.org.crt"), "x").unwrap();
        assert_eq!(find_caddy_certificate(&root, "tak.example.org"), Some(dir.join("tak.example.org.crt")));
        assert_eq!(find_caddy_certificate(&root, "other.example.org"), None);
        assert_eq!(find_caddy_certificate(&root, "../tak.example.org"), None);
        assert_eq!(find_caddy_certificate(&root, ""), None);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn archive_names_carry_a_sortable_utc_date() {
        let at = time::macros::datetime!(2026-11-09 03:05:07 UTC);
        assert_eq!(stamp(at), "20261109T030507Z");
        assert_eq!(parse::backup_file(&format!("{}{}.tar.gz", parse::BACKUP_PREFIX, stamp(at))), Some(false));
    }
}
