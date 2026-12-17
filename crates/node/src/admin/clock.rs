//! REDIX.CLOCK diagnostics/synchronization and REDIX.LOCK entry point.
use super::Admin;
use rr_kernel::{Args, ClockError, ClockState, Reply, integer};

fn parse_state(b: &[u8]) -> Result<ClockState, Reply> {
    ClockState::parse(&String::from_utf8_lossy(b))
        .ok_or_else(|| Reply::err("ERR invalid clock state"))
}
fn integer_arg(b: &[u8], name: &str) -> Result<i64, Reply> {
    integer(b).ok_or_else(|| Reply::Error(format!("ERR invalid {name}")))
}
fn kv_reply(items: &[(&str, String)]) -> Reply {
    Reply::Map(
        items
            .iter()
            .flat_map(|(k, v)| [Reply::bulk(*k), Reply::Bulk(v.as_bytes().to_vec())])
            .collect(),
    )
}
fn clock_error(e: ClockError) -> Reply {
    Reply::Error(e.to_string())
}
pub(super) fn command(admin: &Admin, a: &Args) -> Reply {
    if a[0].eq_ignore_ascii_case(b"REDIX.LOCK") {
        return admin.engine.locks_command(a);
    }
    let sub = a.get(1).map(|x| x.to_ascii_uppercase()).unwrap_or_default();
    let args = if a.len() > 2 { &a[2..] } else { &[][..] };
    let clock = admin.engine.clock();
    match sub.as_slice() {
        b"" | b"NOW" if args.is_empty() => {
            let s = clock.sample();
            let usable = if clock.enabled() { s.trusted() } else { true };
            let mode = if clock.enabled() { "bounded" } else { "legacy" };
            Reply::Map(vec![
                Reply::bulk("mode"),
                Reply::bulk(mode),
                Reply::bulk("earliest_ns"),
                Reply::Bulk(s.earliest_ns.to_string().into_bytes()),
                Reply::bulk("latest_ns"),
                Reply::Bulk(s.latest_ns.to_string().into_bytes()),
                Reply::bulk("earliest_ms"),
                Reply::Bulk(s.earliest_ms().to_string().into_bytes()),
                Reply::bulk("latest_ms"),
                Reply::Bulk(s.latest_ms().to_string().into_bytes()),
                Reply::bulk("state"),
                Reply::bulk(s.state.as_str()),
                Reply::bulk("sync_age_ms"),
                Reply::Int(s.sync_age_ms as i64),
                Reply::bulk("epoch"),
                Reply::Int(s.epoch as i64),
                Reply::bulk("usable"),
                Reply::Int(i64::from(usable)),
            ])
        }
        b"STATUS" if args.is_empty() => {
            let s = clock.sample();
            let c = clock.config();
            let usable = if c.enabled { s.trusted() } else { true };
            let mode = if c.enabled { "bounded" } else { "legacy" };
            kv_reply(&[
                ("mode", mode.into()),
                ("source", c.source.clone()),
                ("state", s.state.as_str().into()),
                ("usable", i64::from(usable).to_string()),
                ("earliest_ns", s.earliest_ns.to_string()),
                ("latest_ns", s.latest_ns.to_string()),
                ("width_ns", s.width_ns().to_string()),
                ("epsilon_us", (s.epsilon_ns() / 1000).to_string()),
                ("sync_age_ms", s.sync_age_ms.to_string()),
                ("max_sync_age_ms", c.max_sync_age_ms.to_string()),
                ("base_error_us", c.base_error_us.to_string()),
                ("drift_ppm", c.drift_ppm.to_string()),
                ("max_clock_error_us", c.max_clock_error_us.to_string()),
                ("interval_width_us", c.interval_width_us.to_string()),
                ("leap_handling", c.leap_handling.as_str().into()),
                ("trusted_states", c.trusted_states.clone()),
                (
                    "commit_wait",
                    if c.commit_wait { "yes" } else { "no" }.into(),
                ),
                ("commit_wait_timestamp", "latest".into()),
                ("commit_wait_max_ms", c.max_wait_ms.to_string()),
                ("pending_commits", clock.pending_commits().to_string()),
                ("last_commit_ts_ms", clock.last_commit_ts_ms().to_string()),
                ("epoch", s.epoch.to_string()),
            ])
        }
        b"SYNC" if args.len() == 2 => {
            let e = match integer_arg(&args[0], "earliest_ns") {
                Ok(v) => v,
                Err(r) => return r,
            };
            let l = match integer_arg(&args[1], "latest_ns") {
                Ok(v) => v,
                Err(r) => return r,
            };
            match clock.sync(e, l) {
                Ok(()) => Reply::Status("OK"),
                Err(err) => clock_error(err),
            }
        }
        b"STATE" if args.len() == 1 || args.len() == 3 => {
            let state = match parse_state(&args[0]) {
                Ok(s) => s,
                Err(r) => return r,
            };
            if args.len() == 3 {
                let e = match integer_arg(&args[1], "earliest_ns") {
                    Ok(v) => v,
                    Err(r) => return r,
                };
                let l = match integer_arg(&args[2], "latest_ns") {
                    Ok(v) => v,
                    Err(r) => return r,
                };
                if let Err(err) = clock.sync(e, l) {
                    return clock_error(err);
                }
            }
            match clock.set_state(state) {
                Ok(()) => Reply::Status("OK"),
                Err(err) => clock_error(err),
            }
        }
        b"RESET" if args.is_empty() => match clock.reset() {
            Ok(()) => {
                admin.engine.clear_locks();
                Reply::Status("OK")
            }
            Err(err) => clock_error(err),
        },
        b"COMMIT" if args.is_empty() => match clock.wait_commit_and_timestamp() {
            Ok(ts) => Reply::Bulk(ts.to_string().into_bytes()),
            Err(err) => clock_error(err),
        },
        b"COMMITWAIT" if args.len() == 1 || args.len() == 3 => {
            let ts = match integer_arg(&args[0], "commit_timestamp") {
                Ok(v) if v >= 0 => v,
                _ => return Reply::err("ERR invalid commit_timestamp"),
            };
            let timeout = if args.len() == 3 {
                if !args[1].eq_ignore_ascii_case(b"TIMEOUT") {
                    return Reply::err("ERR syntax error");
                }
                match integer_arg(&args[2], "timeout") {
                    Ok(v) if v >= 0 => Some(v as u64),
                    _ => return Reply::err("ERR invalid timeout"),
                }
            } else {
                None
            };
            match clock.commit_wait(ts, timeout) {
                Ok(_) => Reply::Status("OK"),
                Err(err) => clock_error(err),
            }
        }
        b"HELP" => Reply::Array(vec![
            Reply::bulk("REDIX.CLOCK NOW"),
            Reply::bulk("REDIX.CLOCK STATUS"),
            Reply::bulk("REDIX.CLOCK SYNC <earliest_ns> <latest_ns>"),
            Reply::bulk("REDIX.CLOCK STATE <state> [<earliest_ns> <latest_ns>]"),
            Reply::bulk("REDIX.CLOCK RESET"),
            Reply::bulk("REDIX.CLOCK COMMIT"),
            Reply::bulk("REDIX.CLOCK COMMITWAIT <commit_timestamp_ms> [TIMEOUT <ms>]"),
            Reply::bulk("REDIX.LOCK ACQUIRE|RENEW|RELEASE|INSPECT ..."),
        ]),
        _ => Reply::err("ERR unknown subcommand or wrong number of arguments for 'redix.clock'"),
    }
}
