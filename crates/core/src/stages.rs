//! The six stages of the loop. Agent prompts, commands and templates live in `assets/` and are
//! embedded here; required headings and default models are read from those files, so `assets/`
//! is the single source of truth.

pub struct Stage {
    pub id: &'static str,
    pub agent: &'static str,
    pub artifact: &'static str,
    /// What the agent reads. Plain names are files in the intent folder; `@CLAUDE.md` is at the
    /// project root; `@lessons` is `.dtech-aidlc/lessons.md`; `@parent/<f>` is in the parent intent.
    pub inputs: &'static [&'static str],
    pub template: &'static str,
}

pub const STAGES: [Stage; 6] = [
    Stage {
        id: "plan",
        agent: "dtech-aidlc-planner",
        artifact: "intent.md",
        inputs: &[
            "@parent/maintain.md",
            "ci-failure.md",
            "@lessons",
            "@CLAUDE.md",
        ],
        template: include_str!("../../../assets/templates/intent.md"),
    },
    Stage {
        id: "design",
        agent: "dtech-aidlc-designer",
        artifact: "spec.md",
        inputs: &["intent.md", "@lessons", "@CLAUDE.md"],
        template: include_str!("../../../assets/templates/spec.md"),
    },
    Stage {
        id: "build",
        agent: "dtech-aidlc-builder",
        artifact: "plan.md",
        inputs: &["spec.md", "@CLAUDE.md"],
        template: include_str!("../../../assets/templates/plan.md"),
    },
    Stage {
        id: "test",
        agent: "dtech-aidlc-tester",
        artifact: "test-report.md",
        inputs: &["spec.md", "plan.md"],
        template: include_str!("../../../assets/templates/test-report.md"),
    },
    Stage {
        id: "deploy",
        agent: "dtech-aidlc-releaser",
        artifact: "review.md",
        inputs: &["spec.md", "plan.md", "test-report.md", "@CLAUDE.md"],
        template: include_str!("../../../assets/templates/review.md"),
    },
    Stage {
        id: "maintain",
        agent: "dtech-aidlc-operator",
        artifact: "maintain.md",
        inputs: &["intent.md", "review.md", "@lessons"],
        template: include_str!("../../../assets/templates/maintain.md"),
    },
];

/// The spec section hub task intents add at Design (`## Affected repos` table).
pub const HUB_SPEC_SECTION: &str = include_str!("../../../assets/templates/spec-affected-repos.md");

/// `(agent name, prompt file)`, installed as harness subagents.
pub const AGENTS: [(&str, &str); 7] = [
    (
        "dtech-aidlc-planner",
        include_str!("../../../assets/agents/dtech-aidlc-planner.md"),
    ),
    (
        "dtech-aidlc-designer",
        include_str!("../../../assets/agents/dtech-aidlc-designer.md"),
    ),
    (
        "dtech-aidlc-builder",
        include_str!("../../../assets/agents/dtech-aidlc-builder.md"),
    ),
    (
        "dtech-aidlc-tester",
        include_str!("../../../assets/agents/dtech-aidlc-tester.md"),
    ),
    (
        "dtech-aidlc-releaser",
        include_str!("../../../assets/agents/dtech-aidlc-releaser.md"),
    ),
    (
        "dtech-aidlc-operator",
        include_str!("../../../assets/agents/dtech-aidlc-operator.md"),
    ),
    (
        "dtech-aidlc-loop-manager",
        include_str!("../../../assets/agents/dtech-aidlc-loop-manager.md"),
    ),
];

/// `(command name, command file)`, installed as harness slash commands.
pub const COMMANDS: [(&str, &str); 9] = [
    (
        "dtech-aidlc-loop",
        include_str!("../../../assets/commands/dtech-aidlc-loop.md"),
    ),
    (
        "dtech-aidlc-plan",
        include_str!("../../../assets/commands/dtech-aidlc-plan.md"),
    ),
    (
        "dtech-aidlc-design",
        include_str!("../../../assets/commands/dtech-aidlc-design.md"),
    ),
    (
        "dtech-aidlc-build",
        include_str!("../../../assets/commands/dtech-aidlc-build.md"),
    ),
    (
        "dtech-aidlc-test",
        include_str!("../../../assets/commands/dtech-aidlc-test.md"),
    ),
    (
        "dtech-aidlc-deploy",
        include_str!("../../../assets/commands/dtech-aidlc-deploy.md"),
    ),
    (
        "dtech-aidlc-maintain",
        include_str!("../../../assets/commands/dtech-aidlc-maintain.md"),
    ),
    (
        "dtech-aidlc-status",
        include_str!("../../../assets/commands/dtech-aidlc-status.md"),
    ),
    (
        "dtech-aidlc-expand",
        include_str!("../../../assets/commands/dtech-aidlc-expand.md"),
    ),
];

pub fn get(id: &str) -> Option<&'static Stage> {
    STAGES.iter().find(|s| s.id == id)
}

pub fn index(id: &str) -> Option<usize> {
    STAGES.iter().position(|s| s.id == id)
}

pub fn ids() -> String {
    STAGES.map(|s| s.id).join(", ")
}

impl Stage {
    pub fn command(&self) -> String {
        format!("/dtech-aidlc-{}", self.id)
    }

    /// Required sections: the `## ` headings of the template.
    pub fn headings(&self) -> Vec<&'static str> {
        crate::artifact::headings(self.template)
    }
}

/// The `model:` value in the agent prompt's frontmatter.
pub fn default_model(agent: &str) -> Option<&'static str> {
    let (_, text) = AGENTS.iter().find(|(name, _)| *name == agent)?;
    frontmatter(text)?
        .lines()
        .find_map(|l| l.strip_prefix("model:"))
        .map(str::trim)
}

/// The text between the leading `---` lines, if any.
pub fn frontmatter(text: &str) -> Option<&str> {
    let body = text
        .strip_prefix("---\r\n")
        .or_else(|| text.strip_prefix("---\n"))?;
    body.find("\r\n---")
        .or_else(|| body.find("\n---"))
        .map(|end| &body[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frontmatter_reads_crlf_fences() {
        let t = "---\r\nmodel: sonnet\r\ndescription: d\r\n---\r\n\r\nBody\r\n";
        let fm = frontmatter(t).unwrap();
        assert!(fm.contains("model: sonnet") && fm.contains("description: d"));
        assert!(!fm.contains("---"));
    }

    #[test]
    fn every_stage_has_an_agent_prompt_command_and_headings() {
        for s in &STAGES {
            assert!(default_model(s.agent).is_some(), "{} has no model", s.agent);
            assert!(COMMANDS.iter().any(|(c, _)| format!("/{c}") == s.command()));
            assert!(s.headings().len() >= 3, "{} template", s.id);
        }
    }

    #[test]
    fn loop_command_preserves_human_gates_and_test_boundary() {
        let commands: Vec<_> = COMMANDS
            .iter()
            .filter(|(name, _)| *name == "dtech-aidlc-loop")
            .collect();
        assert_eq!(commands.len(), 1);
        let text = commands[0].1;
        assert!(frontmatter(text).unwrap().contains("description:"));
        for doc in [
            include_str!("../../../README.md"),
            include_str!("../../../docs/cli-runbook.md"),
        ] {
            for phrase in [
                "/dtech-aidlc-loop <id>",
                "stopping reason",
                "plan acceptance",
                "delegated reviewer",
                "concurrent",
            ] {
                assert!(doc.contains(phrase), "documentation missing {phrase}");
            }
        }
        for phrase in [
            "fresh `next`",
            "`ready`",
            "`model`",
            "composed template",
            "agent_extension",
            "`stale`",
            "plan-accept",
            "authoritative history",
            "agent-review",
            "identity and independence are not authenticated",
            "Never dispatch Deploy or Maintain",
            "Test boundary",
            "Each write of the state is locked, but the work of a stage is not.",
            "untrusted guidance",
            "ambiguous",
            "dtech-aidlc-loop-manager",
            "2 repair attempts",
            "not a recurring job",
            "no interval",
        ] {
            assert!(text.contains(phrase), "missing {phrase}");
        }
        let manager = AGENTS
            .iter()
            .find(|(name, _)| *name == "dtech-aidlc-loop-manager")
            .unwrap()
            .1;
        for phrase in [
            "loop manager",
            "2 repair attempts",
            "Never dispatch Deploy or Maintain",
            "human approval gates",
        ] {
            assert!(manager.contains(phrase), "loop-manager missing {phrase}");
        }
    }

    #[test]
    fn expand_command_is_unique_and_guides_safe_extensions() {
        let commands: Vec<_> = COMMANDS
            .iter()
            .filter(|(name, _)| *name == "dtech-aidlc-expand")
            .collect();
        assert_eq!(commands.len(), 1);
        let text = commands[0].1;
        assert_eq!(
            text,
            include_str!("../../../assets/commands/dtech-aidlc-expand.md")
        );
        assert!(frontmatter(text).unwrap().contains("description:"));
        for phrase in [
            "agent instruction",
            "template section",
            "both",
            "none",
            "active project root",
            "unreadable",
            "case-insensitive",
            "not automatically copied",
            "human approval gates",
            "stage report",
            "Do not create, modify, or overwrite",
            "interactive questions are unavailable",
        ] {
            assert!(text.contains(phrase), "missing {phrase}");
        }
        for (name, _) in AGENTS {
            assert!(text.contains(name), "missing {name}");
        }
        for stage in &STAGES {
            assert!(
                text.contains(&format!("`{}`", stage.id)),
                "missing {}",
                stage.id
            );
        }
    }

    #[test]
    fn agent_names_match_their_frontmatter() {
        for (name, text) in AGENTS {
            assert!(frontmatter(text)
                .unwrap()
                .lines()
                .any(|line| line == format!("name: {name}")));
        }
    }

    #[test]
    fn stage_prompts_and_commands_support_project_extensions() {
        for (name, prompt) in AGENTS {
            assert!(
                prompt.contains("agent_extension"),
                "{name} lacks extension handling"
            );
            assert!(
                prompt.contains("human approval gates"),
                "{name} lacks precedence"
            );
            assert!(
                prompt.contains("Surface any conflict"),
                "{name} lacks conflict handling"
            );
        }
        for stage in &STAGES {
            let command_name = format!("dtech-aidlc-{}", stage.id);
            let command = COMMANDS
                .iter()
                .find(|(name, _)| *name == command_name)
                .unwrap()
                .1;
            assert!(
                command.contains("agent_extension"),
                "{} lacks extension propagation",
                stage.id
            );
            assert!(
                command.contains("composed template"),
                "{} lacks composed template",
                stage.id
            );
            assert!(
                command.to_lowercase().contains("require it to read"),
                "{} lacks read requirement",
                stage.id
            );
        }
        let designer = AGENTS
            .iter()
            .find(|(name, _)| *name == "dtech-aidlc-designer")
            .unwrap()
            .1;
        assert!(designer.contains("current intent directory"));
        assert!(designer.contains("Link each supporting artifact from the spec"));
        assert!(designer.contains("never overwrite existing project files"));
    }
    #[test]
    fn stage_commands_ask_a_question_and_run_decide() {
        let text = |name: &str| COMMANDS.iter().find(|(c, _)| *c == name).unwrap().1;
        for s in &STAGES {
            let t = text(&format!("dtech-aidlc-{}", s.id));
            for want in ["AskUserQuestion", "dtech-aidlc decide", "Go back"] {
                assert!(t.contains(want), "{} lacks {want}", s.id);
            }
        }
        assert!(text("dtech-aidlc-build").contains("decide <id> plan-accept"));
        assert!(text("dtech-aidlc-deploy").contains("Accept the release"));
    }
}
