use async_trait::async_trait;
use config::rsagent::AgentRuntimeConfig;
use serde::{Deserialize, Serialize};
use std::{process::Stdio, sync::Arc};
use tokio::{
    process::Command,
    time::{Duration, Instant, sleep},
};
use uuid::Uuid;

use crate::{NodeRepository, PaginationParams, Result};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InstallPlugin {
    pub name: String,
    pub version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub package_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SshAuth {
    Password(String),
    PrivateKey(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshConnectionRequest {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth: SshAuth,
}

impl SshConnectionRequest {
    pub fn from_parts(
        host: String,
        port: u16,
        username: String,
        password: Option<String>,
        private_key: Option<String>,
    ) -> Result<Self> {
        let auth = if let Some(password) = password {
            SshAuth::Password(password)
        } else if let Some(private_key) = private_key {
            SshAuth::PrivateKey(private_key)
        } else {
            return Err(crate::NodeManageError::InvalidInput(
                "ssh auth requires password or private_key".to_string(),
            ));
        };

        Ok(Self {
            host,
            port,
            username,
            auth,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallRuntimeConfig {
    pub runtime: AgentRuntimeConfig,
}

impl InstallRuntimeConfig {
    pub fn new(install_root: String, register_callback_url: String) -> Self {
        let nodemanage_sync_url = normalize_sync_url(&register_callback_url);
        Self {
            runtime: AgentRuntimeConfig::installer_bootstrap(nodemanage_sync_url, install_root),
        }
    }

    pub fn render(&self) -> Result<String> {
        toml::to_string(&self.runtime)
            .map_err(|err| crate::NodeManageError::Storage(err.to_string()))
    }
}

fn normalize_sync_url(raw: &str) -> String {
    let trimmed = raw.trim_end_matches('/');

    if trimmed.ends_with("/api/nm/v1/agents/sync") {
        return trimmed.to_string();
    }

    if let Some(base) = trimmed.strip_suffix("/api/nodes/agent/register") {
        return format!("{base}/api/nm/v1/agents/sync");
    }

    if let Some(base) = trimmed.strip_suffix("/agent/sync") {
        return format!("{base}/api/nm/v1/agents/sync");
    }

    trimmed.to_string()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallStep {
    EnsureDirectory(String),
    DownloadRsAgent(String),
    DownloadPlugin { name: String, package_url: String },
    WriteRuntimeConfig,
    WriteInstallConf,
    StartAgent,
}

impl InstallStep {
    pub fn plan_for_fresh_install(
        install_root: String,
        rsagent_package_url: String,
        plugins: &[InstallPlugin],
    ) -> Vec<Self> {
        let mut steps = vec![
            Self::EnsureDirectory(install_root.clone()),
            Self::EnsureDirectory(format!("{install_root}/bin")),
            Self::EnsureDirectory(format!("{install_root}/config")),
            Self::EnsureDirectory(format!("{install_root}/plugin")),
            Self::DownloadRsAgent(rsagent_package_url),
        ];

        for plugin in plugins {
            if let Some(package_url) = &plugin.package_url {
                steps.push(Self::DownloadPlugin {
                    name: plugin.name.clone(),
                    package_url: package_url.clone(),
                });
            }
        }

        steps.push(Self::WriteRuntimeConfig);
        steps.push(Self::WriteInstallConf);
        steps.push(Self::StartAgent);
        steps
    }
}

#[async_trait]
pub trait RemoteExecutor: Send + Sync + 'static {
    async fn read_install_conf(
        &self,
        connection: &SshConnectionRequest,
        install_root: &str,
    ) -> Result<Option<String>>;

    async fn execute_install_plan(
        &self,
        connection: &SshConnectionRequest,
        steps: &[InstallStep],
        runtime_config: &str,
        install_conf: &str,
    ) -> Result<()>;
}

#[async_trait]
pub trait RegistrationWaiter: Send + Sync + 'static {
    async fn wait_for_registration(&self, host: &str, timeout_secs: u64) -> Result<()>;
}

#[derive(Debug, Clone, Default)]
pub struct ShellRemoteExecutor;

impl ShellRemoteExecutor {
    fn build_ssh_command(connection: &SshConnectionRequest, script: &str) -> Command {
        let mut command = match &connection.auth {
            SshAuth::Password(password) => {
                let mut cmd = Command::new("sshpass");
                cmd.arg("-p").arg(password).arg("ssh");
                cmd
            }
            SshAuth::PrivateKey(private_key) => {
                let mut cmd = Command::new("ssh");
                cmd.arg("-i").arg(private_key);
                cmd
            }
        };

        command
            .arg("-p")
            .arg(connection.port.to_string())
            .arg(format!("{}@{}", connection.username, connection.host))
            .arg(script)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    fn render_steps(
        &self,
        install_root: &str,
        steps: &[InstallStep],
        runtime_config: &str,
        install_conf: &str,
    ) -> String {
        let mut lines = vec!["set -e".to_string()];

        for step in steps {
            match step {
                InstallStep::EnsureDirectory(path) => {
                    lines.push(format!("mkdir -p '{path}'"));
                }
                InstallStep::DownloadRsAgent(url) => {
                    lines.push(format!(
                        "curl -fsSL '{url}' -o '{install_root}/bin/rsagent-package'"
                    ));
                }
                InstallStep::DownloadPlugin { name, package_url } => {
                    lines.push(format!(
                        "curl -fsSL '{package_url}' -o '{install_root}/plugin/{name}-plugin-package'"
                    ));
                }
                InstallStep::WriteRuntimeConfig => {
                    lines.push(format!(
                        "cat > '{install_root}/config/rsagent.toml' <<'EOF'\n{runtime_config}\nEOF"
                    ));
                }
                InstallStep::WriteInstallConf => {
                    lines.push(format!(
                        "cat > '{install_root}/install.conf' <<'EOF'\n{install_conf}\nEOF"
                    ));
                }
                InstallStep::StartAgent => {
                    lines.push(format!(
                        "if [ -x '{install_root}/bin/rsagent' ]; then '{install_root}/bin/rsagent' --config '{install_root}/config/rsagent.toml' >/tmp/rsagent.log 2>&1 & fi"
                    ));
                }
            }
        }

        lines.join("\n")
    }
}

#[async_trait]
impl RemoteExecutor for ShellRemoteExecutor {
    async fn read_install_conf(
        &self,
        connection: &SshConnectionRequest,
        install_root: &str,
    ) -> Result<Option<String>> {
        let script = format!(
            "if [ -f '{install_root}/install.conf' ]; then cat '{install_root}/install.conf'; fi"
        );
        let output = Self::build_ssh_command(connection, &script)
            .output()
            .await
            .map_err(|err| crate::NodeManageError::Storage(err.to_string()))?;

        if !output.status.success() {
            return Ok(None);
        }

        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if stdout.is_empty() {
            Ok(None)
        } else {
            Ok(Some(stdout))
        }
    }

    async fn execute_install_plan(
        &self,
        connection: &SshConnectionRequest,
        steps: &[InstallStep],
        runtime_config: &str,
        install_conf: &str,
    ) -> Result<()> {
        let install_root = steps
            .iter()
            .find_map(|step| match step {
                InstallStep::EnsureDirectory(path)
                    if !path.ends_with("/bin")
                        && !path.ends_with("/config")
                        && !path.ends_with("/plugin") =>
                {
                    Some(path.clone())
                }
                _ => None,
            })
            .unwrap_or_else(|| "/opt/rsagent".to_string());
        let script = self.render_steps(&install_root, steps, runtime_config, install_conf);
        let output = Self::build_ssh_command(connection, &script)
            .output()
            .await
            .map_err(|err| crate::NodeManageError::Storage(err.to_string()))?;

        if output.status.success() {
            Ok(())
        } else {
            Err(crate::NodeManageError::Storage(
                String::from_utf8_lossy(&output.stderr).trim().to_string(),
            ))
        }
    }
}

#[derive(Debug, Clone)]
pub struct RepositoryRegistrationWaiter<R>
where
    R: NodeRepository,
{
    repository: R,
    poll_interval_secs: u64,
}

impl<R> RepositoryRegistrationWaiter<R>
where
    R: NodeRepository,
{
    pub fn new(repository: R, poll_interval_secs: u64) -> Self {
        Self {
            repository,
            poll_interval_secs,
        }
    }
}

#[async_trait]
impl<R> RegistrationWaiter for RepositoryRegistrationWaiter<R>
where
    R: NodeRepository,
{
    async fn wait_for_registration(&self, host: &str, timeout_secs: u64) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(timeout_secs.max(1));

        loop {
            let page = self.repository.list(PaginationParams::new(1, 100)).await?;
            if page
                .items
                .iter()
                .any(|node| node.endpoint.contains(host) || node.name.contains(host))
            {
                return Ok(());
            }

            if Instant::now() >= deadline {
                return Err(crate::NodeManageError::Storage(format!(
                    "timeout waiting for agent registration for host {host}"
                )));
            }

            sleep(Duration::from_secs(self.poll_interval_secs.max(1))).await;
        }
    }
}

#[derive(Clone)]
pub struct SshRsAgentInstaller {
    executor: Arc<dyn RemoteExecutor>,
    waiter: Arc<dyn RegistrationWaiter>,
    default_plugins: Vec<InstallPlugin>,
    wait_timeout_secs: u64,
}

impl SshRsAgentInstaller {
    pub fn new(
        executor: Arc<dyn RemoteExecutor>,
        waiter: Arc<dyn RegistrationWaiter>,
        default_plugins: Vec<InstallPlugin>,
        wait_timeout_secs: u64,
    ) -> Self {
        Self {
            executor,
            waiter,
            default_plugins,
            wait_timeout_secs,
        }
    }

    fn effective_plugins(&self, request: &ResolvedInstallRequest) -> Vec<InstallPlugin> {
        if request.plugins.is_empty() {
            self.default_plugins.clone()
        } else {
            request.plugins.clone()
        }
    }

    fn rsagent_version_from_url(url: &str) -> String {
        url.rsplit('/').next().unwrap_or(url).to_string()
    }
}

#[async_trait]
impl RsAgentInstaller for SshRsAgentInstaller {
    async fn install(&self, request: ResolvedInstallRequest) -> Result<InstallNodeResult> {
        // Parse ssh_link to get connection details
        let (username, host, ssh_port) = crate::Node::parse_ssh_link(&request.ssh_link)
            .ok_or_else(|| {
                crate::NodeManageError::InvalidInput(format!(
                    "invalid ssh_link in resolved request: {}",
                    request.ssh_link
                ))
            })?;

        let connection = SshConnectionRequest::from_parts(
            host.clone(),
            ssh_port,
            username,
            request.password.clone(),
            request.private_key.clone(),
        )?;

        let plugins = self.effective_plugins(&request);
        let existing_metadata = self
            .executor
            .read_install_conf(&connection, &request.install_root)
            .await?
            .as_deref()
            .map(InstallMetadata::from_install_conf)
            .transpose()?;

        let decision = InstallMetadata::decide(
            existing_metadata.as_ref(),
            &Self::rsagent_version_from_url(&request.rsagent_package_url),
            &plugins,
        );

        let runtime_config = InstallRuntimeConfig::new(
            request.install_root.clone(),
            request.register_callback_url.clone(),
        )
        .render()?;

        let install_conf = InstallMetadata {
            rsagent_version: Self::rsagent_version_from_url(&request.rsagent_package_url),
            plugins: plugins.clone(),
            status: InstallMetadataStatus::Installed,
            updated_at: chrono::Utc::now().to_rfc3339(),
        }
        .to_install_conf()?;

        let steps = match decision {
            InstallDecision::Skip => vec![InstallStep::WriteRuntimeConfig, InstallStep::StartAgent],
            _ => InstallStep::plan_for_fresh_install(
                request.install_root.clone(),
                request.rsagent_package_url.clone(),
                &plugins,
            ),
        };

        self.executor
            .execute_install_plan(&connection, &steps, &runtime_config, &install_conf)
            .await?;

        match self
            .waiter
            .wait_for_registration(&host, self.wait_timeout_secs)
            .await
        {
            Ok(()) => Ok(InstallNodeResult {
                install_id: Uuid::new_v4().to_string(),
                host,
                status: InstallStatus::Registered,
                message: None,
            }),
            Err(err) => Ok(InstallNodeResult {
                install_id: Uuid::new_v4().to_string(),
                host: host.clone(),
                status: InstallStatus::Failed,
                message: Some(err.to_string()),
            }),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InstallMetadataStatus {
    Installing,
    Installed,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallDecision {
    Install,
    Skip,
    Repair,
    Reinstall,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InstallMetadata {
    pub rsagent_version: String,
    #[serde(default)]
    pub plugins: Vec<InstallPlugin>,
    pub status: InstallMetadataStatus,
    pub updated_at: String,
}

impl InstallMetadata {
    pub fn to_install_conf(&self) -> Result<String> {
        toml::to_string(self).map_err(|err| crate::NodeManageError::Storage(err.to_string()))
    }

    pub fn from_install_conf(raw: &str) -> Result<Self> {
        toml::from_str(raw).map_err(|err| crate::NodeManageError::Storage(err.to_string()))
    }

    pub fn decide(
        existing: Option<&Self>,
        required_rsagent_version: &str,
        required_plugins: &[InstallPlugin],
    ) -> InstallDecision {
        let Some(existing) = existing else {
            return InstallDecision::Install;
        };

        if existing.status != InstallMetadataStatus::Installed {
            return InstallDecision::Repair;
        }

        if existing.rsagent_version != required_rsagent_version {
            return InstallDecision::Reinstall;
        }

        let all_plugins_match = required_plugins.iter().all(|required| {
            existing
                .plugins
                .iter()
                .find(|installed| installed.name == required.name)
                .is_some_and(|installed| installed.version == required.version)
        });

        if all_plugins_match {
            InstallDecision::Skip
        } else {
            InstallDecision::Reinstall
        }
    }
}

/// All fields are optional; missing values are resolved from Node or config defaults.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InstallNodeRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ssh_link: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub private_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rsagent_package_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub install_root: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub register_callback_url: Option<String>,
    #[serde(default)]
    pub plugins: Vec<InstallPlugin>,
    #[serde(default)]
    pub labels: Vec<String>,
}

/// Fully-resolved install request with no optional fields.
/// Produced by merging an `InstallNodeRequest` with Node and config defaults.
#[derive(Debug, Clone)]
pub struct ResolvedInstallRequest {
    pub ssh_link: String,
    pub password: Option<String>,
    pub private_key: Option<String>,
    pub rsagent_package_url: String,
    pub install_root: String,
    pub register_callback_url: String,
    pub plugins: Vec<InstallPlugin>,
    pub labels: Vec<String>,
}

impl InstallNodeRequest {
    /// Merge this request with a Node and config defaults to produce a fully-resolved request.
    ///
    /// Priority: request field > Node field > config default.
    pub fn resolve(
        self,
        node: &crate::Node,
        config_defaults: &InstallConfigDefaults,
    ) -> Result<ResolvedInstallRequest> {
        let ssh_link = self
            .ssh_link
            .or_else(|| node.ssh_link.clone())
            .ok_or_else(|| {
                crate::NodeManageError::InvalidInput("ssh_link is required".to_string())
            })?;

        // Validate ssh_link can be parsed
        crate::Node::parse_ssh_link(&ssh_link).ok_or_else(|| {
            crate::NodeManageError::InvalidInput(format!(
                "invalid ssh_link format, expected user@host:port, got: {ssh_link}"
            ))
        })?;

        let password = self.password.or_else(|| node.ssh_password.clone());
        let private_key = self.private_key.or_else(|| node.ssh_private_key.clone());

        // At least one auth method must be present
        if password.is_none() && private_key.is_none() {
            return Err(crate::NodeManageError::InvalidInput(
                "ssh auth requires password or private_key".to_string(),
            ));
        }

        let rsagent_package_url = self
            .rsagent_package_url
            .or_else(|| config_defaults.rsagent_package_url.clone())
            .ok_or_else(|| {
                crate::NodeManageError::InvalidInput(
                    "rsagent_package_url is required (set in request or config)".to_string(),
                )
            })?;
        let install_root = self
            .install_root
            .unwrap_or_else(|| config_defaults.install_root.clone());
        let register_callback_url = self
            .register_callback_url
            .unwrap_or_else(|| config_defaults.register_callback_url.clone());

        Ok(ResolvedInstallRequest {
            ssh_link,
            password,
            private_key,
            rsagent_package_url,
            install_root,
            register_callback_url,
            plugins: if self.plugins.is_empty() {
                config_defaults.plugins.clone()
            } else {
                self.plugins
            },
            labels: if self.labels.is_empty() {
                node.labels.clone()
            } else {
                self.labels
            },
        })
    }
}

/// Config-level defaults used to fill missing fields in InstallNodeRequest.
#[derive(Debug, Clone)]
pub struct InstallConfigDefaults {
    pub rsagent_package_url: Option<String>,
    pub install_root: String,
    pub register_callback_url: String,
    pub plugins: Vec<InstallPlugin>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InstallStatus {
    Pending,
    Installing,
    WaitingRegister,
    Registered,
    Failed,
}

impl InstallStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Installing => "installing",
            Self::WaitingRegister => "waiting_register",
            Self::Registered => "registered",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InstallNodeResult {
    pub install_id: String,
    pub host: String,
    pub status: InstallStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

impl InstallNodeResult {
    pub fn pending(host: String) -> Self {
        Self {
            install_id: Uuid::new_v4().to_string(),
            host,
            status: InstallStatus::Pending,
            message: None,
        }
    }
}

#[async_trait]
pub trait RsAgentInstaller: Clone + Send + Sync + 'static {
    async fn install(&self, request: ResolvedInstallRequest) -> Result<InstallNodeResult>;
}

#[derive(Debug, Clone, Default)]
pub struct NoopRsAgentInstaller;

#[async_trait]
impl RsAgentInstaller for NoopRsAgentInstaller {
    async fn install(&self, request: ResolvedInstallRequest) -> Result<InstallNodeResult> {
        Ok(InstallNodeResult::pending(request.ssh_link))
    }
}
