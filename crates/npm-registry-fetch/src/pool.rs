//! Share idle connections across workers in the same install. Registry credentials
//! remain request headers and are never attached to a pooled agent.
use super::{Config, Url, new_agent};
use std::{
    collections::VecDeque,
    io,
    sync::{Mutex, Weak},
};

struct Entry {
    session: Weak<()>,
    origin: url::Origin,
    agent: ureq::Agent,
}

static AGENTS: Mutex<VecDeque<Entry>> = Mutex::new(VecDeque::new());
const MAX_ORIGINS: usize = 32;

pub(super) fn agent_for(url: &Url, config: &Config) -> io::Result<ureq::Agent> {
    agent_in(&AGENTS, url, config)
}

fn agent_in(pool: &Mutex<VecDeque<Entry>>, url: &Url, config: &Config) -> io::Result<ureq::Agent> {
    let session = config.session();
    let origin = url.origin();
    let find = || {
        let mut agents = pool.lock().unwrap_or_else(|e| e.into_inner());
        agents.retain(|entry| entry.session.strong_count() > 0);
        let hit = agents
            .iter()
            .position(|e| e.session.ptr_eq(&session) && e.origin == origin);
        let entry = hit.and_then(|i| agents.remove(i));
        (agents, entry)
    };
    {
        let (mut agents, hit) = find();
        if let Some(entry) = hit {
            let agent = entry.agent.clone();
            agents.push_front(entry);
            return Ok(agent);
        }
    }
    // Reading a CA bundle must not block other workers. Recheck after building
    // so concurrent first requests converge on one pool.
    let agent = new_agent(url, config)?;
    let (mut agents, hit) = find();
    let entry = hit.unwrap_or(Entry {
        session,
        origin,
        agent,
    });
    let agent = entry.agent.clone();
    agents.push_front(entry);
    agents.truncate(MAX_ORIGINS);
    Ok(agent)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{ptr, sync::Barrier, thread};

    fn origin(i: usize) -> Url {
        Url::parse(&format!("http://127.0.0.1:{}/", 10_000 + i)).unwrap()
    }

    #[test]
    fn recently_used_origins_survive_eviction_and_dead_sessions_are_reaped() {
        let pool = Mutex::default();
        let cfg = Config::default();
        let get = |i| agent_in(&pool, &origin(i), &cfg).unwrap();
        let first = get(0);
        let second = get(1);
        for i in 2..MAX_ORIGINS {
            get(i);
        }
        let promoted = get(0);
        assert!(ptr::eq(first.config(), promoted.config()));
        get(MAX_ORIGINS);
        {
            let entries = pool.lock().unwrap();
            assert_eq!(entries.len(), MAX_ORIGINS);
            assert_eq!(entries[0].origin, origin(MAX_ORIGINS).origin());
            assert_eq!(entries[1].origin, origin(0).origin());
            assert!(entries.iter().all(|e| e.origin != origin(1).origin()));
        }
        assert!(!ptr::eq(second.config(), get(1).config()));
        let clone = cfg.clone();
        drop(cfg);
        let shared = agent_in(&pool, &origin(0), &clone).unwrap();
        assert!(ptr::eq(shared.config(), first.config()));
        drop(clone);
        let next = Config::default();
        let fresh = agent_in(&pool, &origin(0), &next).unwrap();
        assert!(!ptr::eq(fresh.config(), first.config()));
        assert_eq!(pool.lock().unwrap().len(), 1);
    }

    #[test]
    fn concurrent_first_lookups_return_one_agent_per_session_and_origin() {
        let pool = Mutex::default();
        let cfg = Config::default();
        let gate = Barrier::new(8);
        let agents = thread::scope(|scope| {
            let tasks: Vec<_> = (0..8)
                .map(|i| {
                    let gate = &gate;
                    let pool = &pool;
                    let cfg = cfg.clone();
                    scope.spawn(move || {
                        let url = origin(0).join(&format!("package-{i}")).unwrap();
                        gate.wait();
                        agent_in(pool, &url, &cfg).unwrap()
                    })
                })
                .collect();
            tasks
                .into_iter()
                .map(|t| t.join().unwrap())
                .collect::<Vec<_>>()
        });
        for agent in &agents {
            assert!(ptr::eq(agent.config(), agents[0].config()));
        }
        assert_eq!(pool.lock().unwrap().len(), 1);
    }
}
