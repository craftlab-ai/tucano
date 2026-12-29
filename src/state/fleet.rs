//! Tipos e lógica pura de classificação da Visão de Frota (Kanban).

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FleetBucket {
    Attention = 0,
    Running = 1,
    Review = 2,
    Idle = 3,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FleetCard {
    pub conv_id: usize,
    pub project_name: String,
    pub title: String,
    pub branch: Option<String>,
    pub bucket: FleetBucket,
    pub status_label: String,
    pub checkpoint: Option<String>,
}

pub fn classify_fleet_bucket(
    has_permission: bool,
    has_question: bool,
    running: bool,
    has_worktree: bool,
) -> FleetBucket {
    if has_permission || has_question {
        FleetBucket::Attention
    } else if running {
        FleetBucket::Running
    } else if has_worktree {
        FleetBucket::Review
    } else {
        FleetBucket::Idle
    }
}
