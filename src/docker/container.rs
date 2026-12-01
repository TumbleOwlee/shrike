use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

use crate::display::output::{self, LifecycleBox};
use crate::env_spec;
use crate::signal;

/// Name of the throwaway (`--rm`) container owned by this process, if any.
static EPHEMERAL: Mutex<Option<String>> = Mutex::new(None);

pub struct ContainerSpec<'a> {
    pub name: &'a str,
    pub image: &'a str,
    pub platform: Option<&'a str>,
    pub ports: &'a [String],
    pub volumes: &'a [String],
    pub extra_env: &'a [(String, String)],
    pub profile_name: &'a str,
    pub git_root: &'a Path,
    pub global_file: Option<&'a Path>,
    pub project_file: Option<&'a Path>,
    /// Throwaway container (`--rm`): no published ports, removed by docker
    /// when it stops.
    pub ephemeral: bool,
}

pub fn ensure(spec: &ContainerSpec, restart: bool) -> Result<bool, String> {
    if restart && container_exists(spec.name) {
        output::print_lifecycle_box(&LifecycleBox {
            action: "Remove",
            container: spec.name,
            image: None,
            setup_cmd: None,
            platform: spec.platform,
        });
        remove(spec.name);
    }

    output::print_lifecycle_box(&LifecycleBox {
        action: "Create",
        container: spec.name,
        image: Some(spec.image),
        setup_cmd: None,
        platform: spec.platform,
    });

    let profile_content = format!("{}\n{}", spec.profile_name, spec.git_root.display());
    let profile_file = write_profile_file(spec.name, &profile_content)?;

    if container_exists(spec.name) {
        ensure_running(spec.name)?;
        Ok(false) // existing container
    } else {
        create(spec, &profile_file)?;
        Ok(true) // new container
    }
}

fn container_exists(name: &str) -> bool {
    Command::new("docker")
        .args(["container", "inspect", "--format", "ok", name])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn ensure_running(name: &str) -> Result<(), String> {
    let running = Command::new("docker")
        .args([
            "container",
            "inspect",
            "--format",
            "{{.State.Running}}",
            name,
        ])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim() == "true")
        .unwrap_or(false);

    if !running {
        output::print_lifecycle_box(&LifecycleBox {
            action: "Start",
            container: name,
            image: None,
            setup_cmd: None,
            platform: None,
        });
        let status = Command::new("docker")
            .args(["start", name])
            .stdout(Stdio::null())
            .status()
            .map_err(|e| format!("docker start: {e}"))?;
        if !status.success() {
            return Err(format!("docker start {name} failed"));
        }
    }
    Ok(())
}

fn create(spec: &ContainerSpec, profile_file: &Path) -> Result<(), String> {
    let args = run_args(spec, profile_file);

    let status = Command::new("docker")
        .args(&args)
        .stdout(Stdio::null())
        .status()
        .map_err(|e| format!("docker run: {e}"))?;
    if !status.success() {
        return Err("docker run failed".into());
    }
    Ok(())
}

fn run_args(spec: &ContainerSpec, profile_file: &Path) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "run".into(),
        "-d".into(),
        "--init".into(),
        "--name".into(),
        spec.name.into(),
        "-v".into(),
        format!("{}:/workspace", spec.git_root.display()),
        "-v".into(),
        format!("{}:/run/shrike/profile:ro", profile_file.display()),
    ];

    if spec.ephemeral {
        // Ports stay reserved for the persistent container.
        args.push("--rm".into());
    } else {
        for port in spec.ports {
            args.push("-p".into());
            args.push(env_spec::eval_value(port));
        }
    }
    for vol in spec.volumes {
        args.push("-v".into());
        args.push(env_spec::eval_value_with_env(vol, spec.extra_env));
    }

    if let Some(global) = spec.global_file {
        args.push("-v".into());
        args.push(format!("{}:/run/shrike/global.toml:ro", global.display()));
    }
    if let Some(project) = spec.project_file {
        args.push("-v".into());
        args.push(format!("{}:/run/shrike/project.toml:ro", project.display()));
    }

    if let Ok(exe) = std::env::current_exe() {
        args.push("-v".into());
        args.push(format!("{}:/usr/local/bin/shrike:ro", exe.display()));
    } else {
        eprintln!("Warning: failed to get current executable path, shrike CLI will not be available in the container");
    }

    if let Some(platform) = spec.platform {
        args.push("--platform".into());
        args.push(platform.into());
    }

    args.push("--entrypoint".into());
    args.push("sleep".into());
    args.push(spec.image.into());
    args.push("infinity".into());
    args
}

fn profile_file_path(container_name: &str) -> PathBuf {
    std::env::temp_dir()
        .join("shrike-profiles")
        .join(format!("{container_name}.profile"))
}

fn write_profile_file(container_name: &str, content: &str) -> Result<PathBuf, String> {
    let path = profile_file_path(container_name);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(&path, content).map_err(|e| e.to_string())?;
    Ok(path)
}

/// Mark `name` as this process's throwaway container. Call before creating
/// it, so an interrupted `docker run` is still cleaned up.
pub fn register_ephemeral(name: &str) {
    if let Ok(mut slot) = EPHEMERAL.lock() {
        *slot = Some(name.to_owned());
    }
}

/// Remove the registered throwaway container and its profile file. Runs at
/// most once; returns `false` only if the container could not be removed.
pub fn cleanup_ephemeral() -> bool {
    let Some(name) = EPHEMERAL.lock().ok().and_then(|mut slot| slot.take()) else {
        return true;
    };

    // Removal must finish even if the user hits Ctrl-C again.
    signal::ignore();

    output::print_lifecycle_box(&LifecycleBox {
        action: "Remove",
        container: &name,
        image: None,
        setup_cmd: None,
        platform: None,
    });

    let removed = Command::new("docker")
        .args(["rm", "-f", &name])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    // `docker rm -f` can lose a race against docker's own `--rm` removal and
    // report an error although the container is on its way out.
    let gone = removed || wait_until_gone(&name);

    let _ = std::fs::remove_file(profile_file_path(&name));

    if !gone {
        output::warn(&format!(
            "failed to remove container {name}; remove it with `docker rm -f {name}`"
        ));
    }
    gone
}

fn wait_until_gone(name: &str) -> bool {
    for _ in 0..50 {
        if confirmed_missing(name) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

/// True only when docker positively reports the container as absent; an
/// unreachable daemon does not count.
fn confirmed_missing(name: &str) -> bool {
    Command::new("docker")
        .args(["container", "inspect", "--format", "ok", name])
        .output()
        .map(|o| {
            !o.status.success()
                && String::from_utf8_lossy(&o.stderr)
                    .to_lowercase()
                    .contains("no such")
        })
        .unwrap_or(false)
}

pub fn remove(name: &str) {
    let _ = Command::new("docker")
        .args(["rm", "-f", name])
        .stdout(Stdio::null())
        .status();
}

pub fn stop(name: &str) {
    output::print_lifecycle_box(&LifecycleBox {
        action: "Remove",
        container: name,
        image: None,
        setup_cmd: None,
        platform: None,
    });
    remove(name);
}

pub fn stop_all() {
    let Ok(out) = Command::new("docker")
        .args([
            "ps",
            "-a",
            "--filter",
            "name=shrike-",
            "--format",
            "{{.Names}}",
        ])
        .output()
    else {
        return;
    };

    for name in String::from_utf8_lossy(&out.stdout).lines() {
        let name = name.trim();
        if !name.is_empty() {
            stop(name);
        }
    }
}

pub fn run_setup(container: &str, setup_cmd: &str) -> Result<(), String> {
    output::print_lifecycle_box(&LifecycleBox {
        action: "Setup",
        container,
        image: None,
        setup_cmd: Some(setup_cmd),
        platform: None,
    });
    let status = Command::new("docker")
        .args(["exec", container, "sh", "-c", setup_cmd])
        .status()
        .map_err(|e| format!("docker exec setup: {e}"))?;
    if !status.success() {
        return Err(format!(
            "setup command failed (exit {})",
            status.code().unwrap_or(1)
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec<'a>(ports: &'a [String], ephemeral: bool) -> ContainerSpec<'a> {
        ContainerSpec {
            name: "shrike--repo--dev",
            image: "img",
            platform: None,
            ports,
            volumes: &[],
            extra_env: &[],
            profile_name: "dev",
            git_root: Path::new("/repo"),
            global_file: None,
            project_file: None,
            ephemeral,
        }
    }

    #[test]
    fn persistent_container_publishes_ports() {
        let ports = vec!["8080:8080".to_owned()];
        let args = run_args(&spec(&ports, false), Path::new("/tmp/p"));
        assert!(args.windows(2).any(|w| w == ["-p", "8080:8080"]));
        assert!(!args.contains(&"--rm".to_owned()));
    }

    #[test]
    fn ephemeral_container_skips_ports_and_autoremoves() {
        let ports = vec!["8080:8080".to_owned()];
        let args = run_args(&spec(&ports, true), Path::new("/tmp/p"));
        assert!(!args.contains(&"-p".to_owned()));
        assert!(!args.contains(&"8080:8080".to_owned()));
        assert!(args.contains(&"--rm".to_owned()));
    }
}
