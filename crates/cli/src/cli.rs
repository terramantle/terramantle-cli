//! The clap (derive) command tree — resource-first grammar (SPEC §3).
//!
//! The full tree is defined here so `--help` and shell completions are complete
//! even for commands whose logic is stubbed in this slice.

use clap::{Args, Parser, Subcommand};
use clap_complete::Shell;
use tm_config::OutputFormat;
use tm_scaffold::{Artefact, ChangeBase, CiAuth, Structure, VcsProvider, Versioning};

use crate::auth::EnvFormat;

/// Terramantle CLI — discover the registry, push provider lock files, operate state.
#[derive(Debug, Parser)]
#[command(
    name = "terramantle",
    version,
    about,
    long_about = None,
    propagate_version = true
)]
pub struct Cli {
    #[command(flatten)]
    pub global: GlobalArgs,

    #[command(subcommand)]
    pub command: Command,
}

/// Global flags, available on every subcommand (§4.1 layer 1).
#[derive(Debug, Args, Clone, Default)]
#[command(next_help_heading = "Global options")]
pub struct GlobalArgs {
    /// Organization slug (overrides env/context).
    #[arg(long, global = true)]
    pub org: Option<String>,

    /// Default workspace (overrides env/context).
    #[arg(long, global = true)]
    pub workspace: Option<String>,

    /// API base URL.
    #[arg(long, global = true, value_name = "URL")]
    pub api_url: Option<String>,

    /// Config context to use for this invocation.
    #[arg(long, global = true, value_name = "NAME")]
    pub context: Option<String>,

    /// Output format.
    #[arg(short = 'o', long, global = true, value_name = "FORMAT")]
    pub output: Option<OutputFormat>,

    /// Authentication mode (auto|token|client|github|gitlab|device).
    #[arg(long, global = true, value_name = "MODE")]
    pub auth_mode: Option<String>,

    /// Disable coloured output.
    #[arg(long, global = true)]
    pub no_color: bool,

    /// Increase verbosity (repeatable).
    #[arg(short = 'v', long, global = true, action = clap::ArgAction::Count)]
    pub verbose: u8,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Scaffold a repo (manifest + CI + skeleton) for a chosen structure/artefact.
    Init(InitArgs),
    /// Re-scaffold: diff the desired layout against disk and apply the delta.
    Upgrade(UpgradeArgs),
    /// Providers in use in the org.
    Providers {
        #[command(subcommand)]
        command: ProvidersCommand,
    },
    /// Search and inspect registry modules.
    Modules {
        #[command(subcommand)]
        command: ModulesCommand,
    },
    /// Provider lock-file operations.
    Lock {
        #[command(subcommand)]
        command: LockCommand,
    },
    /// State workspace operations.
    State {
        #[command(subcommand)]
        command: StateCommand,
    },
    /// Plan operations: push a saved plan for gating, review and approve it, pull it to apply.
    Plan {
        #[command(subcommand)]
        command: PlanCommand,
    },
    /// What is vulnerable, and which workspaces it reaches.
    ///
    /// Providers, modules and states with critical, high or known-exploited
    /// findings, and every workspace that runs each. Read the "not checked"
    /// lines before calling anything clean.
    Exposure(ExposureArgs),
    /// Connect an AI agent (Claude Code, Cursor, ...) to this org over MCP.
    ///
    /// Speaks MCP on stdin and stdout, using the CLI's own sign-in. An agent
    /// starts it; you do not run it by hand:
    ///
    ///   claude mcp add terramantle -- terramantle mcp
    ///
    /// The agent can look things up and save policy DRAFTS. It cannot approve a
    /// plan, switch a policy on, or change state.
    Mcp,
    /// Which repos the org trusts for keyless CI auth.
    Trust {
        #[command(subcommand)]
        command: TrustCommand,
    },
    /// Check a scaffolded repo is wired up correctly (read-only).
    Doctor(DoctorArgs),
    /// Whole-repo release operations (mono module tagging).
    Repo {
        #[command(subcommand)]
        command: RepoCommand,
    },
    /// Authentication.
    Auth {
        #[command(subcommand)]
        command: AuthCommand,
    },
    /// Manage org/workspace contexts (kubectl-style).
    Context {
        #[command(subcommand)]
        command: ContextCommand,
    },
    /// Configuration.
    Config {
        #[command(subcommand)]
        command: ConfigCommand,
    },
    /// Open the Terramantle portal in your browser.
    Console(ConsoleArgs),
    /// Generate shell completion script.
    Completion {
        /// Shell to generate completions for.
        shell: Shell,
    },
    /// Print version information.
    Version,
}

#[derive(Debug, Args)]
pub struct ExposureArgs {
    /// Only this vulnerability, e.g. CVE-2026-1234.
    #[arg(long, value_name = "ID")]
    pub cve: Option<String>,
    /// Only critical findings (known-exploited ones are always shown).
    #[arg(long)]
    pub critical: bool,
    /// Only what reaches this workspace.
    #[arg(long = "in", value_name = "WORKSPACE")]
    pub within: Option<String>,
}

#[derive(Debug, Args)]
pub struct ConsoleArgs {
    /// Portal path to open, e.g. `org/acme/modules`. Opens the root when omitted.
    pub path: Option<String>,
    /// Portal origin to use instead of the discovered one (also
    /// `TERRAMANTLE_PORTAL_URL`).
    #[arg(long)]
    pub url: Option<String>,
    /// Print the URL instead of launching a browser.
    #[arg(long)]
    pub print: bool,
}

#[derive(Debug, Subcommand)]
pub enum ProvidersCommand {
    /// List the org's managed providers.
    Ls {
        /// Only show at-risk providers.
        #[arg(long)]
        at_risk: bool,
    },
    /// Show versions, trust, and used-by workspaces for a provider.
    Show {
        /// `<ns>/<type>`, e.g. hashicorp/aws.
        provider: String,
        /// Which upstream lineage, when the org manages more than one.
        ///
        /// An org can manage both the terraform.io and opentofu.org lineages of
        /// the same provider. When it does, `providers show` cannot tell which
        /// you mean and says so rather than guessing; this is how you answer.
        #[arg(long, value_parser = ["terraform.io", "opentofu.org", "self_built"])]
        upstream: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum ModulesCommand {
    /// Search the registry.
    Search {
        /// Search query.
        query: String,
        /// Results per page (default 20).
        #[arg(long, value_name = "N")]
        limit: Option<u64>,
        /// Follow pagination to exhaustion (capped at 500).
        #[arg(long)]
        all: bool,
    },
    /// Show a module version.
    Show {
        /// `<ns>/<name>/<provider>`, optionally `@<version>`.
        ///
        /// Detail is per version, so without a `@<version>` suffix the newest
        /// published version is described.
        module: String,
    },
    /// List changed modules + proposed next semver (network-free; CI-consumable).
    Changed {
        /// Include unchanged modules too (not just the changed set).
        #[arg(long)]
        all: bool,
    },
    /// Package · terraform-docs · hash · upload · tag changed modules.
    Publish(ModulePublishArgs),
}

/// `terramantle modules publish` (SCAFFOLD-PUBLISH-AUTH.md §6).
///
/// **name/provider derivation:** `name` = the artefact directory basename (for a
/// poly repo, the repo-root directory basename); `provider` = the `--provider`
/// flag, and — since the manifest carries no provider field — otherwise a hard
/// error asking the user to pass `--provider`.
#[derive(Debug, Args)]
#[command(disable_version_flag = true)]
pub struct ModulePublishArgs {
    /// Publish every changed module.
    #[arg(long)]
    pub all: bool,
    /// Restrict to a named module (repeatable).
    #[arg(long = "module", value_name = "NAME")]
    pub modules: Vec<String>,
    /// Explicit semver2 version (manual versioning). A non-semver2 value exits 2.
    #[arg(long, value_name = "X.Y.Z")]
    pub version: Option<String>,
    /// Bump level override applied to the last tag: major|minor|patch.
    #[arg(long, value_enum)]
    pub bump: Option<BumpArg>,
    /// Provider the module targets, e.g. `aws` (required — see command docs).
    #[arg(long, value_name = "PROVIDER")]
    pub provider: Option<String>,
    /// Optional registry description for the published version.
    #[arg(long, value_name = "TEXT")]
    pub description: Option<String>,
    /// Skip terraform-docs README regeneration (`--docs skip`).
    #[arg(long = "docs", value_enum)]
    pub docs: Option<DocsMode>,
    /// Package + hash only; print what WOULD upload/tag. No network, no tag.
    #[arg(long)]
    pub dry_run: bool,
    /// CI mode: non-interactive + machine output.
    #[arg(long)]
    pub ci: bool,
    /// Assume yes for any confirmation prompt.
    #[arg(long)]
    pub yes: bool,
}

/// `--bump` level for `modules publish` (maps to `tm_release::BumpLevel`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum BumpArg {
    Major,
    Minor,
    Patch,
}

/// `--docs` toggle for `modules publish`. Only `skip` is meaningful (the default
/// — no flag — regenerates docs when terraform-docs is on PATH).
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum DocsMode {
    Skip,
}

#[derive(Debug, Subcommand)]
pub enum RepoCommand {
    /// Compute each module's next version, package it, then create + push the
    /// `<module>@<version>` git tags (mono release step; runs on the default
    /// branch). First release of a module is `<module>@1.0.0`.
    Tag {
        /// Compute + package + print the tags that would be created; no tag, no push.
        #[arg(long)]
        dry_run: bool,
    },
}

/// `terramantle plan …`. The plan surface hangs off the state backend address
/// (`<address>/plan`), so push/pull read the org and workspace from the stack's
/// backend configuration - `.terraform/terraform.tfstate` after `init`, else the
/// `terraform { backend "http" { address } }` block - unless `--address` says otherwise.
#[derive(Debug, Subcommand)]
pub enum PlanCommand {
    /// Push a saved plan (binary + `show -json` render) and get the gate's verdict.
    ///
    /// Pushed WITHOUT --ref, the plan gates the workspace: a blocked one refuses
    /// the next apply (plan still works) until a passing plan is pushed or it is
    /// approved. Pushed WITH --ref (a pull request's plan) it gets a verdict and
    /// never blocks or unblocks the workspace. A CI pipeline on a ref that may
    /// not push state cannot push the gating plan: without --ref its plan is
    /// stored under `ci:<ref>` and the output says it does not gate. Exits 3 when
    /// blocked; warnings alone exit 0. Before uploading, the plan is checked
    /// against the workspace's current state, if it has any, and refused (exit 7)
    /// if it was not made from it.
    Push(PlanPushArgs),
    /// Pull a binary plan (latest for a ref, or by id) to apply it.
    ///
    /// Needs WRITE access to the workspace's state. The server refuses a plan
    /// that is blocked and not approved, and one the state has moved past.
    Pull(PlanPullArgs),
    /// List a workspace's plan versions, newest first.
    Ls {
        /// Workspace key. Defaults to the one in the current directory's backend config.
        workspace: Option<String>,
        /// Rows to show (max 100).
        #[arg(long, value_name = "N", default_value_t = 50)]
        limit: u64,
        /// Directory whose backend config names the workspace (default `.`).
        #[arg(long, value_name = "DIR")]
        chdir: Option<String>,
    },
    /// Show one plan version: verdict, risk, indicators, impact, supply chain,
    /// per-policy results, approvals, findings.
    Show {
        /// Workspace key.
        workspace: String,
        /// Plan version id (from `plan ls` or a push).
        version_id: String,
    },
    /// Approve a blocked plan version. Human logins only; a CI or bot token cannot approve.
    ///
    /// Records YOUR approval of this exact version. An org may require several
    /// approvers, a minimum role, and that the person who pushed a plan does not
    /// approve it; the output says how many approvals it has and needs.
    Approve {
        /// Workspace key.
        workspace: String,
        /// Plan version id (from `plan ls`, `plan show` or a push).
        version_id: String,
        /// Why this plan is approved (at most 500 characters). Kept in the audit log.
        #[arg(long, value_name = "TEXT")]
        reason: String,
    },
}

#[derive(Debug, Args)]
pub struct PlanPushArgs {
    /// The saved plan file from `terraform plan -out=…`. Defaults to `tfplan`, then
    /// `plan.tfplan`, in the working directory. Not needed with `--render-only`.
    pub tfplan: Option<String>,
    /// Mark this as a pull request's (or branch's) plan, e.g. `pr-42`: it gets a
    /// verdict but never blocks or unblocks the workspace. Omit it for the plan
    /// that gates the apply.
    #[arg(long = "ref", value_name = "REF")]
    pub plan_ref: Option<String>,
    /// Working directory: where `terraform init` ran and the backend config lives (default `.`).
    #[arg(long, value_name = "DIR")]
    pub chdir: Option<String>,
    /// A pre-rendered `terraform show -json` file, instead of running the binary.
    #[arg(long, value_name = "FILE")]
    pub render: Option<String>,
    /// Backend address to use instead of the one in the Terraform config.
    #[arg(long, value_name = "URL")]
    pub address: Option<String>,
    /// terraform-compatible binary for `show -json` (also TERRAMANTLE_TF_BIN; default: tofu, then terraform).
    #[arg(long, value_name = "BIN")]
    pub tf_bin: Option<String>,
    /// Push a plan that fails the pre-flight (the workspace has state, and the
    /// plan was not made from it) anyway, for the record. It still cannot be applied.
    #[arg(long)]
    pub allow_stale: bool,
    /// Push the render only (needs --render). Such a plan is not pullable, and it
    /// can raise a block but never lift one or satisfy "require a passing plan".
    #[arg(long)]
    pub render_only: bool,
    /// With --render-only: the state serial the plan was made from. `show -json`
    /// does not carry it, so without this the server cannot tell if the plan is stale.
    #[arg(long, value_name = "N", requires = "render_only")]
    pub prior_serial: Option<u64>,
    /// With --render-only: the state lineage the plan was made from.
    #[arg(long, value_name = "LINEAGE", requires = "render_only")]
    pub prior_lineage: Option<String>,
}

#[derive(Debug, Args)]
pub struct PlanPullArgs {
    /// Pull the newest plan pushed with this ref. Omit it for the newest plan
    /// pushed without one - the plan that gates the workspace.
    #[arg(long = "ref", value_name = "REF", conflicts_with = "id")]
    pub plan_ref: Option<String>,
    /// Pull one plan version by id.
    #[arg(long, value_name = "ID")]
    pub id: Option<String>,
    /// Download even if the plan can no longer be applied to the workspace's current state.
    #[arg(long)]
    pub allow_stale: bool,
    /// Fail, writing nothing, unless the pulled binary has this sha-256 (64 hex
    /// characters). Use the hash of the plan file the plan job produced, so the
    /// apply job applies that plan and no other.
    #[arg(long, value_name = "SHA256")]
    pub expect_sha: Option<String>,
    /// Where to write the binary (default `plan.tfplan` in the working directory).
    #[arg(long, value_name = "FILE")]
    pub out: Option<String>,
    /// Working directory holding the backend config (default `.`).
    #[arg(long, value_name = "DIR")]
    pub chdir: Option<String>,
    /// Backend address to use instead of the one in the Terraform config.
    #[arg(long, value_name = "URL")]
    pub address: Option<String>,
}

#[derive(Debug, Subcommand)]
pub enum LockCommand {
    /// Upload .terraform.lock.hcl (default ./).
    Push {
        /// Directory (or file) containing .terraform.lock.hcl.
        #[arg(default_value = ".")]
        path: String,
        /// Exit 3 if any pushed provider is at-risk.
        #[arg(long)]
        fail_on_atrisk: bool,
        /// Parse and show posture without uploading.
        #[arg(long)]
        dry_run: bool,
        /// Attribute the push to a git repo URL (X-Git-Repo-URL header).
        #[arg(long, value_name = "URL")]
        repo_url: Option<String>,
        /// Seconds to poll for posture before giving up (default 15).
        #[arg(long, value_name = "SECS", default_value_t = 15)]
        posture_timeout: u64,
        /// Treat unknown posture (poll timeout) as a failure (exit 3).
        #[arg(long)]
        require_posture: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum StateCommand {
    /// List workspaces in the org.
    Ls,
    /// The slowest applies, and what was measured about each.
    ///
    /// Times run from the lock to the last state write, so `init` and the rest
    /// of the CI job are not in them.
    SlowApplies {
        /// How far back to look.
        #[arg(long, value_name = "N", default_value_t = 30)]
        days: u64,
        /// Rows to show.
        #[arg(long, value_name = "N", default_value_t = 20)]
        limit: u64,
    },
    /// Version history for a workspace.
    Versions {
        /// Workspace name.
        workspace: String,
    },
    /// Restore a historical version to latest.
    Promote {
        /// Workspace name.
        workspace: String,
        /// Version id to promote.
        version_id: String,
        /// Skip the confirmation prompt.
        #[arg(long, visible_alias = "force")]
        yes: bool,
    },
    /// Promote the previous (or --to) serial.
    Rollback {
        /// Workspace name.
        workspace: String,
        /// Target serial (defaults to the previous serial).
        #[arg(long, value_name = "SERIAL")]
        to: Option<u64>,
        /// Skip the confirmation prompt.
        #[arg(long, visible_alias = "force")]
        yes: bool,
    },
    /// Force-unlock a workspace.
    Unlock {
        /// Workspace name.
        workspace: String,
        /// Skip the confirmation prompt.
        #[arg(long, visible_alias = "force")]
        yes: bool,
    },
    /// Publish workspaces: upload each `.terraform.lock.hcl` + aggregate posture.
    ///
    /// A fan-out over `lock push` (SCAFFOLD-PUBLISH-AUTH.md §7). Workspaces are
    /// selected as positional names (repeatable), else `--all`/discovery for a
    /// mono repo, else the single poly repo. (Positional names are used rather
    /// than a repeatable `--workspace`, which would collide with the global
    /// `--workspace` flag.)
    Publish {
        /// Workspace names to publish (repeatable). Empty ⇒ `--all`/discovery.
        #[arg(value_name = "WORKSPACE")]
        workspaces: Vec<String>,
        /// Publish every discovered workspace (mono repos).
        #[arg(long)]
        all: bool,
        /// CI mode: non-interactive + machine output.
        #[arg(long)]
        ci: bool,
        /// Exit 3 if any pushed provider is at-risk.
        #[arg(long)]
        fail_on_atrisk: bool,
        /// Seconds to poll for posture before giving up (default 15).
        #[arg(long, value_name = "SECS", default_value_t = 15)]
        posture_timeout: u64,
        /// Treat unknown posture (poll timeout) as a failure under the gate.
        #[arg(long)]
        require_posture: bool,
        /// Attribute the push to a git repo URL (X-Git-Repo-URL header).
        #[arg(long, value_name = "URL")]
        repo_url: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum AuthCommand {
    /// Log in (device flow, or auto in CI).
    Login,
    /// Log out and clear stored tokens.
    Logout,
    /// Show the current identity.
    Whoami,
    /// Print the current bearer token to stdout (for `$(terramantle auth token)`).
    Token,
    /// Print shell exports for `eval "$(terramantle auth env)"`.
    Env {
        /// Output shell dialect.
        #[arg(long, value_enum, default_value = "posix")]
        format: EnvFormat,
        /// Persist a mode-600 dotenv instead of printing to stdout.
        #[arg(long)]
        write: bool,
        /// Path for `--write` (default `~/.config/terramantle/token.env`).
        #[arg(long, value_name = "FILE")]
        path: Option<String>,
        /// Also emit Terraform/OpenTofu credential vars (TF_HTTP_PASSWORD +
        /// per-host TF_TOKEN_* for the module registry and, when an org is
        /// resolved, its provider subdomain).
        #[arg(long)]
        terraform: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum ContextCommand {
    /// List contexts (`*` marks the current one).
    Ls,
    /// Show the current context name.
    Current,
    /// Switch the current context.
    Use {
        /// Context name.
        name: String,
    },
    /// Create or update a context.
    Set {
        /// Context name.
        name: String,
        /// Organization slug.
        #[arg(long)]
        org: Option<String>,
        /// Default workspace.
        #[arg(long)]
        workspace: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum ConfigCommand {
    /// Show the effective resolved config (secrets redacted).
    View,
}

/// `terramantle init` — scaffold a repo (SCAFFOLD-PUBLISH-AUTH.md §2). Each prompt
/// has a flag override; `--yes`/non-TTY runs headless from flags + detected
/// defaults. Enum values parse via each type's `FromStr` (e.g. `--artefact states`
/// is accepted as an alias for `workspaces`).
#[derive(Debug, Args, Default)]
pub struct InitArgs {
    /// Repo layout: `mono` (many artefacts) or `poly` (one). Inferred from the
    /// directory layout, then prompted.
    #[arg(long)]
    pub structure: Option<Structure>,
    /// Artefact type: `modules` or `workspaces` (alias: `states`). Prompted if omitted.
    #[arg(long)]
    pub artefact: Option<Artefact>,
    /// VCS provider. Inferred from the `origin` remote when omitted.
    #[arg(long)]
    pub vcs: Option<VcsProvider>,
    /// OpenTofu version the pipeline pins, e.g. `--tofu 1.13.2`. Plan and apply
    /// always use the same one — a saved plan is only valid for the binary that
    /// produced it.
    #[arg(long, value_delimiter = ',')]
    pub tofu: Option<Vec<String>>,
    /// Scaffold Terramate stack orchestration (workspaces only; default on).
    #[arg(long, conflicts_with = "no_terramate")]
    pub terramate: bool,
    /// Do not scaffold Terramate.
    #[arg(long)]
    pub no_terramate: bool,
    /// Drop the tflint step (and its scaffolded .tflint.hcl).
    #[arg(long)]
    pub no_lint: bool,
    /// Drop the terramantle security-scan gate.
    #[arg(long)]
    pub no_scan: bool,
    /// Drop terraform-docs README regeneration.
    #[arg(long)]
    pub no_docs: bool,
    /// Do not post a plan summary comment on pull/merge requests.
    #[arg(long)]
    pub no_pr_comment: bool,
    /// Branch the pipeline applies from. Detected from git when omitted.
    #[arg(long)]
    pub default_branch: Option<String>,
    /// CI runner label (GitHub only). Default: `ubuntu-latest`.
    #[arg(long)]
    pub runner: Option<String>,
    /// How `--changed` picks its base: `auto` (default) | `all`.
    #[arg(long)]
    pub change_base: Option<ChangeBase>,
    /// CI auth grant: `oidc` (default, keyless) | `bot` (client-credentials).
    #[arg(long = "ci-auth")]
    pub ci_auth: Option<CiAuth>,
    /// Versioning: `conventional` (default) | `manual`.
    #[arg(long)]
    pub versioning: Option<Versioning>,
    /// Do not offer to register this repo under the org's VCS trust.
    #[arg(long)]
    pub no_trust: bool,
    /// Apply without the plan preview and confirmation.
    #[arg(long)]
    pub yes: bool,
}

/// `terramantle upgrade` — idempotent re-scaffold (SCAFFOLD-PUBLISH-AUTH.md §3).
#[derive(Debug, Args)]
pub struct UpgradeArgs {
    /// Print the plan and exit 0 without applying.
    #[arg(long)]
    pub diff: bool,
    /// Print the plan and exit NON-ZERO when the scaffold has drifted, so CI
    /// can gate on it. Implies `--diff`.
    #[arg(long)]
    pub check: bool,
    /// Apply without the confirmation prompt.
    #[arg(long)]
    pub yes: bool,
    /// Restrict the re-scaffold to one output category.
    #[arg(long, value_enum)]
    pub only: Option<OnlyFilter>,
}

/// `terramantle trust` — the org's VCS trust table.
///
/// A trust entry is what lets the registry accept a GitHub/GitLab OIDC token
/// from a repo: the stored subject is matched against the token's `sub` claim.
/// Without one, a correctly scaffolded pipeline still 401s on every call, and
/// nothing in the repo explains why — the missing state is server-side.
#[derive(Debug, Subcommand)]
pub enum TrustCommand {
    /// List the org's trusted subjects.
    Ls,
    /// Trust a repo. Defaults to this repo's `origin` remote.
    Add {
        /// Subject to trust, e.g. `repo:acme/infra` or
        /// `project_path:group/infra`. Derived from `origin` when omitted.
        #[arg(long)]
        subject: Option<String>,
        /// `github` | `gitlab`. Inferred from the remote when omitted.
        #[arg(long)]
        provider: Option<VcsProvider>,
    },
}

/// `terramantle doctor` — read-only checks on a scaffolded repo.
#[derive(Debug, Args, Default)]
pub struct DoctorArgs {
    /// Skip the checks that call the registry (trust, workspaces).
    #[arg(long)]
    pub offline: bool,
}

/// `--only` category filter for `upgrade`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum OnlyFilter {
    /// The CI pipeline + CODEOWNERS (the managed, re-rendered files).
    Ci,
    /// The artefact skeleton (scaffold-once files).
    Skeleton,
}

#[cfg(test)]
mod tests {
    use super::Cli;
    use clap::CommandFactory;

    /// clap's own consistency check over the whole command tree. Catches
    /// conflicts that only surface at parse time — e.g. a subcommand's custom
    /// `--version` colliding with the propagated auto version flag.
    #[test]
    fn command_tree_is_valid() {
        Cli::command().debug_assert();
    }
}
