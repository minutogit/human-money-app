use std::fs;
use std::io::Write;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crate::sync_client;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ServerFlavor {
    Php,
    Rust,
}

impl ServerFlavor {
    pub(super) fn flipped(self) -> Self {
        match self {
            Self::Php => Self::Rust,
            Self::Rust => Self::Php,
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Php => "PHP",
            Self::Rust => "Rust",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ServerPermissionTier {
    PrivateSolo,
    TrustedCircle,
    PublicClub,
}

impl ServerPermissionTier {
    pub(super) fn allow_pow_tickets(self) -> bool {
        matches!(self, Self::PublicClub)
    }
}

#[allow(dead_code)]
pub(super) struct LiveSyncServer {
    pub(super) name: String,
    pub(super) owner_idx: usize,
    pub(super) flavor: ServerFlavor,
    pub(super) tier: ServerPermissionTier,
    pub(super) port: u16,
    pub(super) write_url: String,
    pub(super) read_url: String,
    pub(super) data_dir_name: String,
    pub(super) admin_pubkey: String,
    pub(super) lock_pubkey: String,
    pub(super) server_dir: PathBuf,
    pub(super) config_path: PathBuf,
    child: Option<Child>,
}

impl Drop for LiveSyncServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn repo_root_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

fn allocate_loopback_port() -> Result<u16, String> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|e| format!("Failed to bind ephemeral loopback port: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("Failed to inspect local_addr: {e}"))?
        .port();
    Ok(port)
}

fn deterministic_pepper_hex(seed: u64, name: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(seed.to_le_bytes());
    h.update(b":");
    h.update(name.as_bytes());
    hex::encode(h.finalize())
}

fn write_php_config(
    path: &Path,
    admin_pubkey: &str,
    data_dir: &str,
    tier: ServerPermissionTier,
) -> Result<(), String> {
    let allow_pow = if tier.allow_pow_tickets() {
        "true"
    } else {
        "false"
    };
    let cfg = format!(
        r#"<?php
return [
    'admin_pubkey'         => '{admin_pubkey}',
    'data_dir'             => '{data_dir}',
    'public_base_url'      => null,
    'register_url'         => null,
    'max_members'          => 300,
    'max_total_storage_mb' => 64,
    'max_user_storage_mb'  => 25,
    'disable_rate_limit'   => true,
    'channels' => [
        'card'         => ['max_bytes' => 524288,  'ttl_days' => 30],
        'card_delta'   => ['max_bytes' => 131072,  'ttl_days' => 30],
        'wot'          => ['max_bytes' => 524288,  'ttl_days' => 30],
        'backup'       => ['max_bytes' => 5242880, 'ttl_days' => 180],
        'backup_delta' => ['max_bytes' => 524288,  'ttl_days' => 180],
        'post'         => ['max_bytes' => 524288,  'ttl_days' => 21],
        'media'        => [
            'max_bytes'      => 524288,
            'max_user_count' => 12,
            'max_user_bytes' => 6291456,
            'max_channel_mb' => 512,
            'ttl_days'       => 90,
        ],
    ],
    'lock' => [
        'enabled'                      => true,
        'max_retention_quarter'        => 8159,
        'max_inodes'                   => 50000,
        'max_buckets'                  => 50000,
        'max_entries_per_bucket'       => 1024,
        'max_entries_per_bound_bucket' => 512,
        'pow_base_bits'                => 0,
        'allow_pow_tickets'            => {allow_pow},
        'ticket_pow_bits'              => 8,
        'proposal_timelock_secs'       => 1,
    ],
];
"#
    );
    fs::write(path, cfg).map_err(|e| format!("Failed to write PHP config {}: {e}", path.display()))
}

fn write_rust_config(
    path: &Path,
    server_dir: &Path,
    port: u16,
    admin_pubkey: &str,
    data_dir: &str,
    pepper_hex: &str,
    tier: ServerPermissionTier,
) -> Result<(), String> {
    let bind = format!("127.0.0.1:{port}");
    let public_base_url = format!("http://127.0.0.1:{port}");
    let db_path = server_dir.join("humoco-sync.redb");
    let enable_public = matches!(tier, ServerPermissionTier::PublicClub);
    let gates = if enable_public { "[\"pow\"]" } else { "[]" };
    let allow_pow_tickets = tier.allow_pow_tickets();

    let cfg = format!(
        r#"[server]
bind = "{bind}"
public_base_url = "{public_base_url}"
data_dir = "{data_dir}"
db_path = "{db_path}"
admin_pubkey = "{admin_pubkey}"
server_pepper_hex = "{pepper_hex}"
soft_warning_percent = 80
trusted_proxy_hops = 0

[mode]
enable_admin_app = true
admin_app_profile = "friends"
max_admin_members = 300
max_admin_user_storage_mb = 25
enable_public_registration = {enable_public}
default_public_profile = "free"
registration_gates = {gates}
enable_builtin_ui = false
service_name = "HuMoCo Chaos Rust Sync"
operator_contact = ""
register_path = "/register"

[storage]
max_total_storage_mb = 64
max_free_pool_mb = 32
max_free_users = 1000
inactive_free_account_days = 120
downgrade_grace_days = 7

[media]
max_bytes = 524288
max_user_count = 12
max_user_bytes = 3145728
max_channel_mb = 512
ttl_days = 90

[lock]
enabled = true
max_retention_quarter = 8159
pow_base_bits = 0
allow_pow_tickets = {allow_pow_tickets}
ticket_pow_bits = 8
max_inodes = 50000
max_buckets = 50000
max_entries_per_bucket = 1024
max_entries_per_bound_bucket = 512
pre_freeze_ttl_secs = 1800
proposal_timelock_secs = 1
creator_inactivity_secs = 2592000

[security]
admin_token_hash = ""
api_bearer_token_hash = ""
pow_difficulty_bits = 8
max_registrations_per_ipv4_24_per_day = 10000
max_registrations_per_ipv6_48_per_day = 10000
ip_requests_per_minute = 100000
pubkey_requests_per_minute = 100000

[email]
enabled = false
"#,
        db_path = db_path.display()
    );
    fs::write(path, cfg).map_err(|e| format!("Failed to write Rust config {}: {e}", path.display()))
}

pub(super) struct ServerStartParams<'a> {
    pub(super) root_dir: &'a Path,
    pub(super) seed: u64,
    pub(super) name: &'a str,
    pub(super) owner_idx: usize,
    pub(super) flavor: ServerFlavor,
    pub(super) tier: ServerPermissionTier,
    pub(super) admin_pubkey: &'a str,
    pub(super) data_dir_name: &'a str,
}

impl LiveSyncServer {
    pub(super) async fn start(params: ServerStartParams<'_>) -> Result<Self, String> {
        let ServerStartParams {
            root_dir,
            seed,
            name,
            owner_idx,
            flavor,
            tier,
            admin_pubkey,
            data_dir_name,
        } = params;
        let server_dir = root_dir.join(format!("srv_{name}"));
        fs::create_dir_all(&server_dir)
            .map_err(|e| format!("Failed to create server dir {}: {e}", server_dir.display()))?;

        let mut last_err = String::new();
        for attempt in 0..5 {
            let port = allocate_loopback_port()?;
            let config_path = match flavor {
                ServerFlavor::Php => {
                    let php_src = repo_root_dir().join("humoco-sync").join("php");
                    for fname in [
                        "sync.php",
                        "lock_handler.php",
                        "lock_rotation.php",
                        "index.html",
                        "robots.txt",
                    ] {
                        fs::copy(php_src.join(fname), server_dir.join(fname))
                            .map_err(|e| format!("Failed to copy PHP file {fname}: {e}"))?;
                    }
                    let cfg = server_dir.join("config.php");
                    write_php_config(&cfg, admin_pubkey, data_dir_name, tier)?;
                    cfg
                }
                ServerFlavor::Rust => {
                    let cfg = server_dir.join("config.toml");
                    let pepper = deterministic_pepper_hex(seed, name);
                    write_rust_config(
                        &cfg,
                        &server_dir,
                        port,
                        admin_pubkey,
                        data_dir_name,
                        &pepper,
                        tier,
                    )?;
                    cfg
                }
            };

            let write_url = format!("http://127.0.0.1:{port}/sync.php");
            let read_url = format!("http://127.0.0.1:{port}/{data_dir_name}");

            let mut srv = Self {
                name: name.to_string(),
                owner_idx,
                flavor,
                tier,
                port,
                write_url,
                read_url,
                data_dir_name: data_dir_name.to_string(),
                admin_pubkey: admin_pubkey.to_string(),
                lock_pubkey: String::new(),
                server_dir: server_dir.clone(),
                config_path,
                child: None,
            };

            match srv.spawn_and_wait_ready().await {
                Ok(lock_pub) => {
                    srv.lock_pubkey = lock_pub;
                    return Ok(srv);
                }
                Err(e) => {
                    srv.stop();
                    last_err = format!("attempt {}: {e}", attempt + 1);
                }
            }
        }

        Err(format!(
            "Failed to start {} server '{name}' after 5 attempts: {last_err}",
            flavor.label()
        ))
    }

    async fn spawn_and_wait_ready(&mut self) -> Result<String, String> {
        let log_path = self.server_dir.join("server.log");
        let mut log_file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
            .map_err(|e| format!("Failed to open server log {}: {e}", log_path.display()))?;
        let _ = writeln!(
            log_file,
            "--- spawn {} on port {} ---",
            self.name, self.port
        );
        let stderr_file = log_file
            .try_clone()
            .map_err(|e| format!("Failed to clone server log handle: {e}"))?;

        let mut cmd = match self.flavor {
            ServerFlavor::Php => {
                let mut c = Command::new("php");
                c.arg("-S")
                    .arg(format!("127.0.0.1:{}", self.port))
                    .arg("-t")
                    .arg(&self.server_dir)
                    .arg(self.server_dir.join("sync.php"))
                    .env("PHP_CLI_SERVER_WORKERS", "4");
                c
            }
            ServerFlavor::Rust => {
                let bin = repo_root_dir()
                    .join("humoco-sync")
                    .join("rust")
                    .join("target")
                    .join("debug")
                    .join("humoco-sync-server");
                if !bin.is_file() {
                    return Err(format!(
                        "Missing humoco-sync-server binary at {}",
                        bin.display()
                    ));
                }
                let mut c = Command::new(bin);
                c.arg("serve").arg("--config").arg(&self.config_path);
                c
            }
        };

        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }

        cmd.stdin(Stdio::null())
            .stdout(Stdio::from(log_file))
            .stderr(Stdio::from(stderr_file));

        let child = cmd
            .spawn()
            .map_err(|e| format!("Failed to spawn {} server: {e}", self.flavor.label()))?;
        self.child = Some(child);

        let client = sync_client::create_sync_probe_client();
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            if let Some(ref mut ch) = self.child {
                if let Ok(Some(status)) = ch.try_wait() {
                    let log_tail = fs::read_to_string(&log_path).unwrap_or_default();
                    return Err(format!(
                        "{} server '{}' exited prematurely ({status}). Log:\n{log_tail}",
                        self.flavor.label(),
                        self.name
                    ));
                }
            }
            if let Ok(info) = sync_client::fetch_sync_info(&client, &self.write_url).await {
                if let Some(lock_info) = info.lock {
                    if !lock_info.lock_pub.trim().is_empty() {
                        return Ok(lock_info.lock_pub.trim().to_ascii_lowercase());
                    }
                }
            }
            if Instant::now() >= deadline {
                let log_tail = fs::read_to_string(&log_path).unwrap_or_default();
                return Err(format!(
                    "{} server '{}' timed out waiting for ?info on {}. Log:\n{log_tail}",
                    self.flavor.label(),
                    self.name,
                    self.write_url
                ));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    pub(super) fn stop(&mut self) {
        if let Some(mut ch) = self.child.take() {
            #[cfg(unix)]
            {
                // Terminate the entire process group cleanly first so PHP worker children exit too.
                let pgid_target = format!("-{}", ch.id());
                let _ = Command::new("kill")
                    .args(["-TERM", "--", &pgid_target])
                    .status();
                let wait_until = Instant::now() + Duration::from_millis(400);
                while Instant::now() < wait_until {
                    if let Ok(Some(_)) = ch.try_wait() {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                let _ = Command::new("kill")
                    .args(["-KILL", "--", &pgid_target])
                    .status();
            }
            let _ = ch.kill();
            let _ = ch.wait();
        }
    }

    pub(super) async fn restart(&mut self) -> Result<(), String> {
        self.stop();
        let lock_pub = self.spawn_and_wait_ready().await?;
        self.lock_pubkey = lock_pub;
        Ok(())
    }

    pub(super) fn is_running(&mut self) -> bool {
        let Some(ref mut ch) = self.child else {
            return false;
        };
        matches!(ch.try_wait(), Ok(None))
    }

    pub(super) async fn run_lock_gc(&mut self, now_secs: u64) -> Result<String, String> {
        let was_running = self.is_running();
        let out = match self.flavor {
            ServerFlavor::Php => {
                let handler = self.server_dir.join("lock_handler.php");
                let out = Command::new("php")
                    .arg(&handler)
                    .arg("--gc")
                    .arg(format!("--config={}", self.config_path.display()))
                    .arg(format!("--now={now_secs}"))
                    .output()
                    .map_err(|e| format!("Failed to invoke PHP lock GC: {e}"))?;
                if !out.status.success() {
                    return Err(format!(
                        "PHP lock GC failed ({}): {}",
                        out.status,
                        String::from_utf8_lossy(&out.stderr)
                    ));
                }
                String::from_utf8_lossy(&out.stdout).trim().to_string()
            }
            ServerFlavor::Rust => {
                // redb opens the DB exclusively, so stop the live daemon briefly and restart cleanly.
                self.stop();
                let bin = repo_root_dir()
                    .join("humoco-sync")
                    .join("rust")
                    .join("target")
                    .join("debug")
                    .join("humoco-sync-server");
                let out = Command::new(bin)
                    .arg("lock-gc")
                    .arg("--config")
                    .arg(&self.config_path)
                    .arg("--now-secs")
                    .arg(now_secs.to_string())
                    .output()
                    .map_err(|e| format!("Failed to invoke Rust lock-gc: {e}"))?;
                if !out.status.success() {
                    return Err(format!(
                        "Rust lock-gc failed ({}): {}",
                        out.status,
                        String::from_utf8_lossy(&out.stderr)
                    ));
                }
                String::from_utf8_lossy(&out.stdout).trim().to_string()
            }
        };
        if was_running && !self.is_running() {
            self.restart().await?;
        }
        Ok(out)
    }
}
