//! Remote domain list + a small emergency fallback.
//!
//! The remote list is the only source of truth: the server enforces the same
//! set in `/etc/trojan/domains.txt`. The hardcoded list below exists solely so
//! a first launch with no cache and no network still routes the most common
//! services; it is replaced as soon as a fetch succeeds.
//!
//! This is an anti-*sanction* tool, not a censorship circumvention VPN. The
//! fallback therefore contains only services that block Iranian IPs (AI,
//! developer, cloud, game platforms). Censored-but-not-sanctioned services
//! (social networks, messengers, video sites) are deliberately absent.

pub const DOMAINS_URLS: &[&str] = &["https://tools.haiocloud.com/domains.txt"];

pub const FALLBACK_DOMAINS: &[&str] = &[
    // Google (AI, Cloud, Play, developer) — sanctioned for Iranian IPs.
    "google.com",
    "gstatic.com",
    "googleapis.com",
    "googleusercontent.com",
    "ggpht.com",
    "withgoogle.com",
    // AI providers
    "openai.com",
    "chatgpt.com",
    "oaistatic.com",
    "oaiusercontent.com",
    "anthropic.com",
    "claude.ai",
    "perplexity.ai",
    "huggingface.co",
    "hf.co",
    "deepseek.com",
    "mistral.ai",
    "cohere.com",
    "groq.com",
    "together.ai",
    "fireworks.ai",
    "replicate.com",
    "midjourney.com",
    "elevenlabs.io",
    "runwayml.com",
    "stability.ai",
    "suno.com",
    "udio.com",
    "kiro.dev",
    "kiro.aws.dev",
    // Developer / package registries
    "github.com",
    "githubusercontent.com",
    "github.io",
    "githubassets.com",
    "gitlab.com",
    "bitbucket.org",
    "atlassian.com",
    "npmjs.com",
    "registry.npmjs.org",
    "yarnpkg.com",
    "pypi.org",
    "pythonhosted.org",
    "files.pythonhosted.org",
    "crates.io",
    "rust-lang.org",
    "go.dev",
    "golang.org",
    "proxy.golang.org",
    "docker.com",
    "docker.io",
    "hub.docker.com",
    "registry-1.docker.io",
    "auth.docker.io",
    "jetbrains.com",
    // Cloud / hosting / design
    "cloudflare.com",
    "cloudflare-dns.com",
    "workers.dev",
    "vercel.com",
    "netlify.com",
    "heroku.com",
    "digitalocean.com",
    "linode.com",
    "aws.amazon.com",
    "amazonaws.com",
    "azure.com",
    "microsoft.com",
    "visualstudio.com",
    "adobe.com",
    "figma.com",
    "unity.com",
    "unity3d.com",
    "unrealengine.com",
    "epicgames.com",
    // Game platforms that block Iranian IPs
    "roblox.com",
];
