//! Tests of where agents may run: the hosts, the probes, and the container findings (plan
//! agent-protection §5.4–§5.8, §9).

use super::*;

fn path(p: &str) -> PathBuf {
    PathBuf::from(p)
}

fn env_path(p: &str) -> EnvPath {
    EnvPath::new(p).expect("absolute")
}

fn host(name: &str) -> AgentHost {
    AgentHost::try_from(name.parse::<EnvId>().expect("an id")).expect("an agent host")
}

fn ssh_host() -> SshHost {
    SshHost::new(None, "build-01", None).expect("a host")
}

/// guru's directories as a user `me` has them, with Podman's and the session bus's sockets.
fn local() -> LocalDirs {
    LocalDirs {
        home: Some(path("/home/me")),
        config: Some(path("/home/me/.config/guru")),
        state: Some(path("/home/me/.local/state/guru")),
        runtime: Some(path("/run/user/1000/guru")),
        cache: Some(path("/home/me/.cache/guru")),
        run: Some(path("/run/user/1000/guru")),
        control: Some(path("/run/user/1000/guru/ssh")),
        ssh_auth_sock: Some(path("/run/user/1000/ssh-agent.sock")),
        host_control: vec![
            path("/run/user/1000/podman/podman.sock"),
            path("/var/run/docker.sock"),
            path("/run/user/1000/bus"),
            path("/run/user/1000/systemd"),
        ],
    }
}

fn mount(source: &str, destination: &str) -> HostMount {
    HostMount {
        source: path(source),
        resolved: true,
        socket: false,
        destination: env_path(destination),
        writable: true,
    }
}

const ID: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// A devcontainer of `/home/me/src/app`, which it mounts at `/workspaces/app`, and nothing else.
fn devcontainer() -> ContainerFacts {
    ContainerFacts {
        id: ID.to_owned(),
        name: ContainerName::new("app-dev").expect("a name"),
        devcontainer: true,
        project: Some(path("/home/me/src/app")),
        isolation: Isolation::default(),
        mounts: vec![mount("/home/me/src/app", "/workspaces/app")],
    }
}

fn with_mount(source: &str, destination: &str) -> ContainerFacts {
    let mut facts = devcontainer();
    facts.mounts.push(mount(source, destination));
    facts
}

fn assess_container(facts: ContainerFacts) -> Assessment {
    assess(&HostFacts::Container(facts), &local(), None)
}

fn refused_findings(assessment: &Assessment) -> Vec<Finding> {
    match assessment {
        Assessment::Refused(PlacementError::GivesControl { findings, .. }) => findings.clone(),
        other => panic!("expected a refusal for control, got {other:?}"),
    }
}

fn asked(assessment: &Assessment) -> Vec<Finding> {
    match assessment {
        Assessment::Ask(findings) => findings.clone(),
        other => panic!("expected a question, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------
// Hosts.
// ---------------------------------------------------------------------------------------------

#[test]
fn the_local_environment_is_never_an_agent_host() {
    assert_eq!(
        AgentHost::try_from(EnvId::Local),
        Err(PlacementError::Local)
    );
    assert_eq!(
        AgentHost::try_from(EnvId::default()),
        Err(PlacementError::Local)
    );
}

#[test]
fn ssh_hosts_and_containers_are_agent_hosts() {
    for name in ["ssh://alice@build-01:2222", "container://app"] {
        let env: EnvId = name.parse().expect("an environment id");
        let host = AgentHost::try_from(env.clone()).expect("an agent host");
        assert_eq!(host.as_env_id(), &env);
        assert_eq!(host.to_string(), name);
    }
}

#[test]
fn the_local_environment_is_always_refused() {
    for local in [LocalDirs::default(), local()] {
        assert_eq!(
            assess(&HostFacts::Local, &local, None),
            Assessment::Refused(PlacementError::Local)
        );
    }
}

#[test]
fn facts_are_of_their_environment_s_kind() {
    let container: EnvId = "container://app-dev".parse().expect("an id");
    let ssh: EnvId = "ssh://build-01".parse().expect("an id");
    let facts = HostFacts::Container(devcontainer());
    assert!(facts.is_of(&container));
    assert!(!facts.is_of(&ssh));
    assert!(!facts.is_of(&EnvId::Local));
    assert!(HostFacts::Local.is_of(&EnvId::Local));
    assert!(!HostFacts::Local.is_of(&container));
}

// ---------------------------------------------------------------------------------------------
// SSH hosts.
// ---------------------------------------------------------------------------------------------

fn ssh(control: Probe, home: Option<Probe>, state: Probe, config: Option<Probe>) -> HostFacts {
    HostFacts::Ssh(SshFacts {
        host: ssh_host(),
        control_dir: control,
        home,
        state_dir: state,
        config_dir: config,
    })
}

#[test]
fn a_host_that_matches_nothing_is_allowed() {
    let facts = ssh(
        Probe::NotMatched,
        Some(Probe::NotMatched),
        Probe::NotMatched,
        None,
    );
    assert_eq!(assess(&facts, &local(), None), Assessment::Allowed);
}

#[test]
fn a_host_that_reads_the_control_directory_is_this_machine() {
    let facts = ssh(
        Probe::Matched,
        Some(Probe::Matched),
        Probe::Matched,
        Some(Probe::Matched),
    );
    let Assessment::Refused(error) = assess(&facts, &local(), None) else {
        panic!("refused");
    };
    assert_eq!(
        error.to_string(),
        "ssh://build-01 is this machine reached as you, or shares guru's private directory \
         (/run/user/1000/guru/ssh): agents do not run in the local environment"
    );
}

#[test]
fn a_shared_home_directory_is_refused() {
    let facts = ssh(
        Probe::NotMatched,
        Some(Probe::Matched),
        Probe::Matched,
        None,
    );
    let Assessment::Refused(error) = assess(&facts, &local(), None) else {
        panic!("refused");
    };
    assert_eq!(
        error,
        PlacementError::SharedDirectory {
            host: ssh_host(),
            dir: GuruDir::Home,
            path: path("/home/me"),
        }
    );
    assert_eq!(
        error.to_string(),
        "ssh://build-01 shares your home directory with this machine (/home/me): an agent \
         there could change your files and guru's settings"
    );
}

#[test]
fn shared_state_and_configuration_directories_are_refused() {
    let state = ssh(Probe::NotMatched, None, Probe::Matched, None);
    let Assessment::Refused(error) = assess(&state, &local(), None) else {
        panic!("refused");
    };
    assert_eq!(
        error.to_string(),
        "ssh://build-01 shares guru's state directory with this machine \
         (/home/me/.local/state/guru): an agent there could change guru's settings and trust \
         records"
    );
    let config = ssh(
        Probe::NotMatched,
        Some(Probe::NotMatched),
        Probe::NotMatched,
        Some(Probe::Matched),
    );
    assert!(matches!(
        assess(&config, &local(), None),
        Assessment::Refused(PlacementError::SharedDirectory {
            dir: GuruDir::Config,
            ..
        })
    ));
}

#[test]
fn checks_that_could_not_run_say_why() {
    let error = PlacementError::Unchecked {
        host: host("ssh://build-01"),
        cause: CheckFailure::Timeout,
    };
    assert_eq!(
        error.to_string(),
        "could not check whether ssh://build-01 is this machine: the check timed out"
    );
    let error = PlacementError::Unchecked {
        host: host("container://app"),
        cause: CheckFailure::Engine(EngineProblem::HostConfig),
    };
    assert!(
        error
            .to_string()
            .starts_with("could not check how container://app is isolated: "),
        "{error}"
    );
}

// ---------------------------------------------------------------------------------------------
// The probe's output.
// ---------------------------------------------------------------------------------------------

#[test]
fn probe_output_is_one_line_for_each_probe() {
    let token = "a".repeat(TOKEN_LEN);
    let output = format!("{token}\n\n{token}\n\n");
    assert_eq!(
        parse_probe_output(output.as_bytes(), 4),
        Ok(vec![token.clone(), String::new(), token, String::new()])
    );
    assert_eq!(parse_probe_output(b"\n\n", 2), Ok(vec![String::new(); 2]));
}

#[test]
fn short_long_and_extra_line_output_is_refused() {
    assert_eq!(
        parse_probe_output(b"\n", 2),
        Err(ProbeError::Lines {
            expected: 2,
            found: 1
        })
    );
    assert_eq!(
        parse_probe_output(b"\n\n\n", 2),
        Err(ProbeError::Lines {
            expected: 2,
            found: 3
        })
    );
    assert_eq!(
        parse_probe_output(b"", 1),
        Err(ProbeError::Lines {
            expected: 1,
            found: 0
        })
    );
    assert_eq!(
        parse_probe_output(b"x", 1),
        Err(ProbeError::Lines {
            expected: 1,
            found: 1
        })
    );
    let long = "a".repeat(2 * (TOKEN_LEN + 1) + 1);
    assert_eq!(
        parse_probe_output(long.as_bytes(), 2),
        Err(ProbeError::TooLong)
    );
}

#[test]
fn output_that_is_not_utf8_is_refused_and_never_shown() {
    assert_eq!(parse_probe_output(b"\xff\n", 1), Err(ProbeError::NotUtf8));
    let error = parse_probe_output(b"secret\nmore\n", 1).expect_err("too many lines");
    assert!(!error.to_string().contains("secret"));
}

// ---------------------------------------------------------------------------------------------
// Containers.
// ---------------------------------------------------------------------------------------------

#[test]
fn a_plain_devcontainer_is_allowed() {
    assert_eq!(assess_container(devcontainer()), Assessment::Allowed);
}

#[test]
fn a_container_the_cli_did_not_make_is_refused() {
    let facts = ContainerFacts {
        devcontainer: false,
        ..devcontainer()
    };
    let Assessment::Refused(error) = assess_container(facts) else {
        panic!("refused");
    };
    assert_eq!(
        error.to_string(),
        "container://app-dev was not started by the Dev Containers CLI: agents run only in a \
         devcontainer or on an SSH host"
    );
}

#[test]
fn mounting_root_or_home_is_refused() {
    for (source, what) in [
        ("/", RootOrHome::Root),
        ("/home", RootOrHome::AboveHome),
        ("/home/me", RootOrHome::Home),
    ] {
        let found = refused_findings(&assess_container(with_mount(source, "/host")));
        assert!(
            matches!(
                found.as_slice(),
                [Finding::MountsRootOrHome { what: w, .. }, ..] if *w == what
            ),
            "{source}: {found:?}"
        );
    }
}

#[test]
fn a_directory_above_home_is_not_called_the_home_directory() {
    // Review agent-protection L-2.
    let shown = |source: &str| {
        refused_findings(&assess_container(with_mount(source, "/host")))
            .first()
            .map(ToString::to_string)
            .unwrap_or_default()
    };
    assert_eq!(shown("/"), "it mounts / (the root directory) at /host");
    assert_eq!(
        shown("/home"),
        "it mounts /home (a directory that holds your home directory) at /host"
    );
    assert_eq!(
        shown("/home/me"),
        "it mounts /home/me (your home directory) at /host"
    );
}

#[test]
fn a_file_inside_a_guru_directory_is_refused() {
    let found = refused_findings(&assess_container(with_mount(
        "/home/me/.config/guru/config.toml",
        "/cfg",
    )));
    assert_eq!(
        found,
        [Finding::MountsGuruDir {
            source: path("/home/me/.config/guru/config.toml"),
            destination: env_path("/cfg"),
            dir: GuruDir::Config,
        }]
    );
    // A directory that holds one of guru's directories counts too.
    let found = refused_findings(&assess_container(with_mount("/home/me/.local", "/l")));
    assert!(found.iter().any(|f| matches!(
        f,
        Finding::MountsGuruDir {
            dir: GuruDir::State,
            ..
        }
    )));
    // A control socket.
    let found = refused_findings(&assess_container(with_mount(
        "/run/user/1000/guru/ssh/c-0123456789abcdef",
        "/s",
    )));
    assert!(found.iter().any(|f| matches!(
        f,
        Finding::MountsGuruDir {
            dir: GuruDir::Control,
            ..
        }
    )));
}

#[test]
fn engine_sockets_the_session_bus_and_user_systemd_are_refused() {
    for source in [
        "/run/user/1000/podman/podman.sock",
        "/var/run/docker.sock",
        "/run/user/1000/bus",
        "/run/user/1000/systemd",
        // Review agent-protection H-2: the manager's sockets are inside its directory.
        "/run/user/1000/systemd/private",
        "/run/user/1000/systemd/notify",
        "/run/user/1000/systemd/user.control",
        "/run/user/1000/podman",
        "/var/run",
    ] {
        let found = refused_findings(&assess_container(with_mount(source, "/x")));
        assert!(
            found
                .iter()
                .any(|f| matches!(f, Finding::MountsHostControl { .. })),
            "{source}: {found:?}"
        );
    }
}

#[test]
fn refusals_list_their_findings_in_the_transcript() {
    let mut facts = with_mount("/home/me", "/home/me");
    facts.mounts.push(mount(
        "/run/user/1000/podman/podman.sock",
        "/run/podman.sock",
    ));
    let Assessment::Refused(error) = assess_container(facts) else {
        panic!("refused");
    };
    assert_eq!(
        error.to_string(),
        "container://app-dev gives the agent control of this machine (see the agent transcript)"
    );
    assert_eq!(
        error.details(),
        [
            "  - it mounts /home/me (your home directory) at /home/me",
            "  - it mounts /run/user/1000/podman/podman.sock (a socket that starts programs on \
             this machine) at /run/podman.sock",
            "agents do not run where they can reach this machine",
        ]
    );
}

#[test]
fn weakened_isolation_is_asked_about_riskiest_first() {
    let mut facts = with_mount("/home/me/data", "/data");
    facts.isolation = Isolation {
        privileged: true,
        namespaces: vec![Namespace::Network],
        unconfined: vec!["seccomp=unconfined".into()],
        devices: true,
        cap_add: vec!["SYS_ADMIN".into()],
    };
    assert_eq!(
        asked(&assess_container(facts)),
        [
            Finding::Privileged,
            Finding::HostNamespace(Namespace::Network),
            Finding::Unconfined("seccomp=unconfined".into()),
            Finding::Devices,
            Finding::CapAdd(vec!["SYS_ADMIN".into()]),
            Finding::HostFiles {
                source: path("/home/me/data"),
                destination: env_path("/data"),
            },
        ]
    );
}

#[test]
fn credentials_inside_the_project_are_asked_about() {
    let mut facts = devcontainer();
    facts.project = Some(path("/home/me"));
    facts.mounts = vec![
        mount("/home/me/src/app", "/workspaces/app"),
        mount("/home/me/.ssh", "/root/.ssh"),
    ];
    // A project folder of the home directory counts as none: both mounts are asked about.
    let found = asked(&assess_container(facts));
    assert_eq!(
        found,
        [
            Finding::Credentials {
                source: path("/home/me/.ssh"),
                destination: env_path("/root/.ssh"),
            },
            Finding::HostFiles {
                source: path("/home/me/src/app"),
                destination: env_path("/workspaces/app"),
            },
        ]
    );
    // The SSH agent's socket, even inside the project.
    let local = LocalDirs {
        ssh_auth_sock: Some(path("/home/me/src/app/.agent.sock")),
        ..local()
    };
    let facts = with_mount("/home/me/src/app/.agent.sock", "/ssh-agent");
    let found = asked(&assess(&HostFacts::Container(facts), &local, None));
    // The project's own mount holds the socket, so it gives the agent the SSH agent too.
    assert_eq!(
        found,
        [
            Finding::Credentials {
                source: path("/home/me/src/app"),
                destination: env_path("/workspaces/app"),
            },
            Finding::Credentials {
                source: path("/home/me/src/app/.agent.sock"),
                destination: env_path("/ssh-agent"),
            },
        ]
    );
}

#[test]
fn a_project_folder_that_is_not_mounted_counts_as_none() {
    let mut facts = devcontainer();
    facts.project = Some(path("/home/me/src"));
    let found = asked(&assess_container(facts));
    assert_eq!(
        found,
        [Finding::HostFiles {
            source: path("/home/me/src/app"),
            destination: env_path("/workspaces/app"),
        }]
    );
}

#[test]
fn a_project_folder_of_home_counts_as_none() {
    let mut facts = devcontainer();
    facts.project = Some(path("/home/me"));
    assert!(matches!(assess_container(facts), Assessment::Ask(_)));
    // Nor one that holds one of guru's directories.
    let mut facts = devcontainer();
    facts.project = Some(path("/run/user/1000"));
    facts.mounts = vec![mount("/run/user/1000", "/w")];
    assert!(matches!(assess_container(facts), Assessment::Refused(_)));
}

#[test]
fn sockets_and_unresolved_sources_are_asked_about() {
    let mut facts = devcontainer();
    facts.mounts.push(HostMount {
        socket: true,
        ..mount("/home/me/src/app/run.sock", "/run.sock")
    });
    facts.mounts.push(HostMount {
        resolved: false,
        ..mount("/srv/locked/x", "/x")
    });
    assert_eq!(
        asked(&assess_container(facts)),
        [
            Finding::Socket {
                source: path("/home/me/src/app/run.sock"),
                destination: env_path("/run.sock"),
            },
            Finding::Unresolved {
                source: path("/srv/locked/x"),
                destination: env_path("/x"),
            },
        ]
    );
}

#[test]
fn engine_sockets_are_refused_without_xdg_runtime_dir() {
    // `LocalDirs` always holds the `/run/user/{euid}` forms; without a runtime directory the
    // other directories may be missing, and the sockets are still refused.
    let local = LocalDirs {
        runtime: None,
        run: None,
        control: None,
        ..local()
    };
    let facts = HostFacts::Container(with_mount("/run/user/1000/podman/podman.sock", "/p"));
    assert!(matches!(
        assess(&facts, &local, None),
        Assessment::Refused(PlacementError::GivesControl { .. })
    ));
}

#[test]
fn an_acknowledgement_allows_only_what_it_names_for_its_container() {
    let mut facts = devcontainer();
    facts.isolation.privileged = true;
    let facts = HostFacts::Container(facts);
    let ack = Acknowledged {
        container_id: ID.to_owned(),
        findings: vec![Finding::Privileged],
    };
    assert_eq!(assess(&facts, &local(), Some(&ack)), Assessment::Allowed);
    // A partial acknowledgement asks again.
    let HostFacts::Container(mut more) = facts.clone() else {
        unreachable!()
    };
    more.isolation.devices = true;
    assert_eq!(
        assess(&HostFacts::Container(more), &local(), Some(&ack)),
        Assessment::Ask(vec![Finding::Privileged, Finding::Devices])
    );
}

#[test]
fn an_acknowledgement_for_another_container_id_is_ignored() {
    let mut facts = devcontainer();
    facts.isolation.privileged = true;
    let ack = Acknowledged {
        container_id: "f".repeat(64),
        findings: vec![Finding::Privileged],
    };
    assert_eq!(
        assess(&HostFacts::Container(facts), &local(), Some(&ack)),
        Assessment::Ask(vec![Finding::Privileged])
    );
}

#[test]
fn a_refusing_finding_is_never_acknowledged() {
    let facts = with_mount("/home/me", "/home/me");
    let findings = container_findings(&facts, &local());
    let ack = Acknowledged {
        container_id: ID.to_owned(),
        findings,
    };
    assert!(matches!(
        assess(&HostFacts::Container(facts), &local(), Some(&ack)),
        Assessment::Refused(_)
    ));
}

#[test]
fn findings_show_outside_text_visibly() {
    let finding = Finding::HostFiles {
        source: path("/srv/a\nb"),
        destination: env_path("/x\u{1b}[2J"),
    };
    let text = finding.to_string();
    assert!(!text.contains('\n') && !text.contains('\u{1b}'), "{text:?}");
    let finding = Finding::CapAdd(vec!["NET\nADMIN".into()]);
    assert!(!finding.to_string().contains('\n'));
}

#[test]
fn ranks_follow_the_order_of_risk() {
    let order = [
        Finding::MountsRootOrHome {
            source: path("/"),
            destination: env_path("/"),
            what: RootOrHome::Root,
        },
        Finding::Privileged,
        Finding::HostNamespace(Namespace::Pid),
        Finding::Unconfined(String::new()),
        Finding::Devices,
        Finding::CapAdd(Vec::new()),
        Finding::HostFiles {
            source: path("/x"),
            destination: env_path("/x"),
        },
    ];
    assert!(order.windows(2).all(|w| w[0].rank() < w[1].rank()));
    assert_eq!(order[0].tier(), Tier::Refuse);
    assert_eq!(order[1].tier(), Tier::Ask);
}
