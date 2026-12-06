//! The issue trackers Hive can read, declared once: what each is called, the
//! fields its form asks for and the ways it can be signed in to. The store
//! validates a tracker against this table, `hive tracker kinds` prints it and
//! the console draws its form from it, so the three never disagree.

use serde::Serialize;

/// One field of a tracker's form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct TrackerField {
    pub label: &'static str,
    pub placeholder: &'static str,
    /// What the field holds when the owner leaves it alone; `""` for none.
    pub default: &'static str,
    pub required: bool,
    pub help: &'static str,
}

/// One way to sign in to a tracker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct TrackerAuth {
    /// `none`, `basic` or `bearer`.
    pub name: &'static str,
    pub label: &'static str,
    /// What the user field is called; `""` when this sign-in has none.
    pub user_label: &'static str,
    pub user_placeholder: &'static str,
    /// What the secret is called; `""` when this sign-in has none.
    pub secret_label: &'static str,
    pub help: &'static str,
}

/// One kind of issue tracker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct TrackerKind {
    pub kind: &'static str,
    pub title: &'static str,
    pub about: &'static str,
    pub url: TrackerField,
    pub scope: TrackerField,
    pub filter: TrackerField,
    /// The first one is the kind's default.
    pub auths: &'static [TrackerAuth],
}

const NO_SIGN_IN: TrackerAuth = TrackerAuth {
    name: "none",
    label: "No sign-in (public issues only)",
    user_label: "",
    user_placeholder: "",
    secret_label: "",
    help: "Hive reads what anyone can read without an account.",
};

const JQL_HELP: &str = "A JQL condition that picks the issues Hive may work on. Hive adds the project and \"not done\" itself, so write the condition only, without ORDER BY.";
const LABELS_HELP: &str = "Only open issues that carry every one of these labels become tasks; separate several with commas. Keep a label on a public repository: anyone can open an issue there, but only its maintainers can label one. Empty takes every open issue.";

/// Every kind, in the order the console offers them: the most used first
/// (Stack Overflow Developer Survey 2025: GitHub 81 %, Jira 46 %, GitLab
/// 36 %, Azure DevOps 17 % of respondents), with Jira's two editions together.
pub const TRACKER_KINDS: &[TrackerKind] = &[
    TrackerKind {
        kind: "jira-cloud",
        title: "Jira Cloud",
        about: "Jira run by Atlassian, at an atlassian.net address.",
        url: TrackerField {
            label: "Site address",
            placeholder: "https://yourcompany.atlassian.net",
            default: "",
            required: true,
            help: "The address you open Jira at, without anything after .net.",
        },
        scope: TrackerField {
            label: "Project key",
            placeholder: "SHOP",
            default: "",
            required: false,
            help: "The letters in front of an issue's number: SHOP in SHOP-42. Leave it empty to read every project the filter matches.",
        },
        filter: TrackerField {
            label: "Filter (JQL)",
            placeholder: "labels = hive",
            default: "labels = hive",
            required: false,
            help: JQL_HELP,
        },
        auths: &[
            TrackerAuth {
                name: "basic",
                label: "Email and API token",
                user_label: "Atlassian account email",
                user_placeholder: "you@company.com",
                secret_label: "API token",
                help: "Create a token at https://id.atlassian.com/manage-profile/security/api-tokens. Hive only reads, so a read-only scoped token is enough.",
            },
            NO_SIGN_IN,
        ],
    },
    TrackerKind {
        kind: "jira-dc",
        title: "Jira Data Center",
        about: "Jira your company runs on its own servers (Data Center or Server).",
        url: TrackerField {
            label: "Jira address",
            placeholder: "https://jira.yourcompany.com",
            default: "",
            required: true,
            help: "The address you open Jira at, with its path when it has one (https://issues.example.org/jira).",
        },
        scope: TrackerField {
            label: "Project key",
            placeholder: "SHOP",
            default: "",
            required: false,
            help: "The letters in front of an issue's number: SHOP in SHOP-42. Leave it empty to read every project the filter matches.",
        },
        filter: TrackerField {
            label: "Filter (JQL)",
            placeholder: "labels = hive",
            default: "labels = hive",
            required: false,
            help: JQL_HELP,
        },
        auths: &[
            TrackerAuth {
                name: "bearer",
                label: "Personal access token",
                user_label: "",
                user_placeholder: "",
                secret_label: "Personal access token",
                help: "Create one in Jira under your profile picture, Profile, Personal Access Tokens (Jira 8.14 and later).",
            },
            TrackerAuth {
                name: "basic",
                label: "User name and password",
                user_label: "Jira user name",
                user_placeholder: "dana",
                secret_label: "Password",
                help: "For a Jira older than 8.14, or one where tokens are switched off.",
            },
            NO_SIGN_IN,
        ],
    },
    TrackerKind {
        kind: "github",
        title: "GitHub Issues",
        about: "The issues of one repository on GitHub or GitHub Enterprise Server.",
        url: TrackerField {
            label: "API address",
            placeholder: "https://api.github.com",
            default: "https://api.github.com",
            required: true,
            help: "Leave it as it is for github.com. For GitHub Enterprise Server use https://your-server/api/v3.",
        },
        scope: TrackerField {
            label: "Repository",
            placeholder: "owner/name",
            default: "",
            required: true,
            help: "The owner and the name as in the repository's address: rust-lang/cargo.",
        },
        filter: TrackerField {
            label: "Labels",
            placeholder: "hive",
            default: "hive",
            required: false,
            help: LABELS_HELP,
        },
        auths: &[
            TrackerAuth {
                name: "bearer",
                label: "Access token",
                user_label: "",
                user_placeholder: "",
                secret_label: "Access token",
                help: "A fine-grained personal access token with read access to Issues of this repository is enough.",
            },
            NO_SIGN_IN,
        ],
    },
    TrackerKind {
        kind: "gitlab",
        title: "GitLab Issues",
        about: "The issues of one project on GitLab.com or a GitLab you run yourself.",
        url: TrackerField {
            label: "GitLab address",
            placeholder: "https://gitlab.com",
            default: "https://gitlab.com",
            required: true,
            help: "Leave it as it is for gitlab.com. For your own GitLab use the address you open it at.",
        },
        scope: TrackerField {
            label: "Project",
            placeholder: "group/project",
            default: "",
            required: true,
            help: "The path as in the project's address (group/subgroup/project), or its numeric project ID.",
        },
        filter: TrackerField {
            label: "Labels",
            placeholder: "hive",
            default: "hive",
            required: false,
            help: LABELS_HELP,
        },
        auths: &[
            TrackerAuth {
                name: "bearer",
                label: "Access token",
                user_label: "",
                user_placeholder: "",
                secret_label: "Access token",
                help: "A personal or project access token with the read_api scope is enough.",
            },
            NO_SIGN_IN,
        ],
    },
    TrackerKind {
        kind: "azure-devops",
        title: "Azure DevOps",
        about: "The work items of one project in Azure Boards (Services or Server).",
        url: TrackerField {
            label: "Organization address",
            placeholder: "https://dev.azure.com/yourorg",
            default: "",
            required: true,
            help: "For Azure DevOps Server use the collection's address (https://your-server/tfs/DefaultCollection).",
        },
        scope: TrackerField {
            label: "Project",
            placeholder: "Shop",
            default: "",
            required: true,
            help: "The project's name as Azure DevOps shows it.",
        },
        filter: TrackerField {
            label: "Tags",
            placeholder: "hive",
            default: "hive",
            required: false,
            help: "Only open work items that carry every one of these tags become tasks; separate several with commas. Leave it empty to take every open work item.",
        },
        auths: &[
            TrackerAuth {
                name: "basic",
                label: "Personal access token",
                user_label: "",
                user_placeholder: "",
                secret_label: "Personal access token",
                help: "Create one under User settings, Personal access tokens, with the scope Work Items (Read).",
            },
            TrackerAuth {
                name: "bearer",
                label: "Microsoft Entra token",
                user_label: "",
                user_placeholder: "",
                secret_label: "Access token",
                help: "For an organization that has switched personal access tokens off. Such a token expires within hours, so the reference must point at something that renews it.",
            },
        ],
    },
];

/// A label as it reads inside a sentence: "Personal access token" becomes
/// "personal access token", while an acronym or a name keeps its capital
/// ("API token", "Jira user name", "GitLab address").
pub fn in_sentence(label: &str) -> String {
    let first = label.split_whitespace().next().unwrap_or_default();
    let letters = first.chars().filter(|c| c.is_alphabetic()).count();
    let capitals = first.chars().filter(|c| c.is_uppercase()).count();
    let name = ["Atlassian", "Jira", "Microsoft", "Azure"].contains(&first);
    // More than one capital in the first word: an acronym or a CamelCase name.
    if name || (letters > 1 && capitals > 1) {
        return label.to_string();
    }
    let mut chars = label.chars();
    match chars.next() {
        Some(c) => c.to_lowercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// The catalogue row of `kind`.
pub fn tracker_kind(kind: &str) -> Option<&'static TrackerKind> {
    TRACKER_KINDS.iter().find(|k| k.kind == kind)
}

/// What a person calls `kind`; the word itself for one the table lacks.
pub fn tracker_kind_title(kind: &str) -> &str {
    tracker_kind(kind).map_or(kind, |k| k.title)
}

impl TrackerKind {
    /// The sign-in named `name`, when this kind offers it.
    pub fn auth(&self, name: &str) -> Option<&'static TrackerAuth> {
        self.auths.iter().find(|a| a.name == name)
    }

    /// Whether this kind speaks Jira's query language in its filter.
    pub fn is_jira(&self) -> bool {
        self.kind.starts_with("jira-")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_has_a_default_sign_in_and_words_for_each_field() {
        let mut seen = std::collections::BTreeSet::new();
        for k in TRACKER_KINDS {
            assert!(seen.insert(k.kind), "{} is listed twice", k.kind);
            assert!(crate::is_slug(k.kind), "{} is not a slug", k.kind);
            assert!(!k.title.is_empty() && !k.about.is_empty(), "{}", k.kind);
            assert!(!k.auths.is_empty(), "{} has no sign-in", k.kind);
            for f in [&k.url, &k.scope, &k.filter] {
                assert!(
                    !f.label.is_empty() && !f.placeholder.is_empty() && !f.help.is_empty(),
                    "{} has a field without words",
                    k.kind
                );
            }
            assert!(k.url.required, "{} needs an address", k.kind);
            for a in k.auths {
                assert!(
                    ["none", "basic", "bearer"].contains(&a.name),
                    "{}: {}",
                    k.kind,
                    a.name
                );
                assert!(!a.label.is_empty() && !a.help.is_empty(), "{}", k.kind);
                // A sign-in with no secret is the open one, and only that one.
                assert_eq!(a.secret_label.is_empty(), a.name == "none", "{}", k.kind);
                // Only user-and-secret sign-ins ask for a user.
                assert!(
                    a.user_label.is_empty() || a.name == "basic",
                    "{}: {} asks for a user",
                    k.kind,
                    a.name
                );
            }
        }
        assert_eq!(
            TRACKER_KINDS.iter().map(|k| k.kind).collect::<Vec<_>>(),
            ["jira-cloud", "jira-dc", "github", "gitlab", "azure-devops"]
        );
    }

    #[test]
    fn a_label_inside_a_sentence_keeps_acronyms_and_names() {
        for (label, said) in [
            ("Personal access token", "personal access token"),
            ("Site address", "site address"),
            ("Email and API token", "email and API token"),
            ("Filter (JQL)", "filter (JQL)"),
            ("API token", "API token"),
            ("API address", "API address"),
            ("Atlassian account email", "Atlassian account email"),
            ("Jira user name", "Jira user name"),
            ("GitLab address", "GitLab address"),
            ("Microsoft Entra token", "Microsoft Entra token"),
            (
                "No sign-in (public issues only)",
                "no sign-in (public issues only)",
            ),
            ("", ""),
        ] {
            assert_eq!(in_sentence(label), said);
        }
        // Every label of the catalogue goes through it without losing a capital
        // that is not its first letter.
        for k in TRACKER_KINDS {
            for label in [k.url.label, k.scope.label, k.filter.label]
                .into_iter()
                .chain(
                    k.auths
                        .iter()
                        .flat_map(|a| [a.label, a.user_label, a.secret_label]),
                )
            {
                let said = in_sentence(label);
                assert_eq!(
                    said.chars().skip(1).collect::<String>(),
                    label.chars().skip(1).collect::<String>()
                );
            }
        }
    }

    #[test]
    fn a_kind_is_found_by_its_word_and_titled_for_a_person() {
        assert_eq!(tracker_kind("jira-dc").unwrap().title, "Jira Data Center");
        assert!(tracker_kind("jira-dc").unwrap().is_jira());
        assert!(!tracker_kind("github").unwrap().is_jira());
        assert!(tracker_kind("trello").is_none());
        assert_eq!(tracker_kind_title("azure-devops"), "Azure DevOps");
        assert_eq!(tracker_kind_title("trello"), "trello");
        let cloud = tracker_kind("jira-cloud").unwrap();
        assert_eq!(cloud.auths[0].name, "basic");
        assert!(cloud.auth("bearer").is_none());
        assert_eq!(cloud.auth("none").unwrap().secret_label, "");
    }
}
