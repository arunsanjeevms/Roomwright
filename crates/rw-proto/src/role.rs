use serde::{Deserialize, Serialize};

/// What a console may do on a student PC. The role is fixed by the enrolment
/// file an administrator installs, and the student side enforces it.
///
/// Later roles include everything earlier ones allow, so they compare by order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// See screens and status.
    Viewer,
    /// Run a lesson: help, message, share, set rules.
    Teacher,
    /// Everything, including the remote shell and deleting files.
    Admin,
}

impl Role {
    pub fn allows(self, needed: Role) -> bool {
        self >= needed
    }

    pub fn label(self) -> &'static str {
        match self {
            Role::Viewer => "Viewer",
            Role::Teacher => "Teacher",
            Role::Admin => "Admin",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Role::*;

    #[test]
    fn each_role_includes_the_ones_below_it() {
        assert!(Admin.allows(Teacher) && Admin.allows(Viewer) && Teacher.allows(Viewer));
        assert!(!Viewer.allows(Teacher) && !Teacher.allows(Admin));
    }
}
