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
    let session = config.session();
    let origin = url.origin();
    let find = || {
        let mut agents = AGENTS.lock().unwrap_or_else(|e| e.into_inner());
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
