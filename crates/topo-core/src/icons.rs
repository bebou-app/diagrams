//! Bundled vector icon library (exact port of `src/lib/icons.ts`).

use serde::Serialize;

use crate::official_icons::{OFFICIAL_ICONS, OfficialIcon};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ProviderStyle {
    pub id: &'static str,
    pub tag: &'static str,
    pub fg: &'static str,
    pub bg: &'static str,
}

pub const PROVIDERS: &[(&str, ProviderStyle)] = &[
    ("aws", ProviderStyle { id: "aws", tag: "AWS", fg: "#D97706", bg: "rgba(245, 158, 11, 0.13)" }),
    ("gcp", ProviderStyle { id: "gcp", tag: "GCP", fg: "#2563EB", bg: "rgba(37, 99, 235, 0.12)" }),
    ("azure", ProviderStyle { id: "azure", tag: "Azure", fg: "#0284C7", bg: "rgba(2, 132, 199, 0.12)" }),
    ("k8s", ProviderStyle { id: "k8s", tag: "K8s", fg: "#326CE5", bg: "rgba(50, 108, 229, 0.13)" }),
    ("sec", ProviderStyle { id: "sec", tag: "Sec", fg: "#DC2626", bg: "rgba(220, 38, 38, 0.12)" }),
    ("net", ProviderStyle { id: "net", tag: "Net", fg: "#0D9488", bg: "rgba(13, 148, 136, 0.12)" }),
    ("ml", ProviderStyle { id: "ml", tag: "ML", fg: "#7C3AED", bg: "rgba(124, 58, 237, 0.12)" }),
    ("uml", ProviderStyle { id: "uml", tag: "UML", fg: "#4338CA", bg: "rgba(67, 56, 202, 0.11)" }),
    ("agent", ProviderStyle { id: "agent", tag: "Agent", fg: "#4F46E5", bg: "rgba(79, 70, 229, 0.12)" }),
    ("generic", ProviderStyle { id: "generic", tag: "Node", fg: "#52525B", bg: "rgba(113, 113, 122, 0.12)" }),
];

pub const ICON_GLYPHS: &[(&str, &str)] = &[
    // Security & Network
    ("sec/user", r#"<circle cx="12" cy="8.2" r="3.4" fill="none" stroke="C" stroke-width="1.8"/><path d="M5.5 19.2c.8-3.4 3.2-5.2 6.5-5.2s5.7 1.8 6.5 5.2" fill="none" stroke="C" stroke-width="1.8" stroke-linecap="round"/>"#),
    ("sec/bastion", r#"<rect x="5.5" y="10.5" width="13" height="9" rx="2.2" fill="none" stroke="C" stroke-width="1.8"/><path d="M8.5 10.5V8a3.5 3.5 0 017 0v2.5" fill="none" stroke="C" stroke-width="1.8"/><circle cx="12" cy="15" r="1.3" fill="C"/>"#),
    ("sec/vault", r#"<polygon points="12,3.5 20,8 20,16 12,20.5 4,16 4,8" fill="none" stroke="C" stroke-width="1.8"/><circle cx="12" cy="11.5" r="2.2" fill="C"/>"#),
    ("sec/firewall", r#"<rect x="4" y="6" width="16" height="12" rx="2" fill="none" stroke="C" stroke-width="1.8"/><path d="M4 10h16M4 14h16M9.5 6v4M14.5 10v4M9.5 14v4" stroke="C" stroke-width="1.4"/>"#),
    ("net/router", r#"<circle cx="12" cy="12" r="7.5" fill="none" stroke="C" stroke-width="1.8"/><path d="M8 12h8M12 8v8M9.5 9.5l5 5M14.5 9.5l-5 5" stroke="C" stroke-width="1.4" stroke-linecap="round"/>"#),
    ("net/vpn", r#"<path d="M5 12h14M12 5v14" stroke="C" stroke-width="1.5" stroke-dasharray="2 2"/><rect x="8" y="8" width="8" height="8" rx="2" fill="C" opacity="0.2" stroke="C" stroke-width="1.7"/>"#),

    // ML / Transformer / Pedagogic
    ("ml/tokens", r#"<rect x="3.5" y="8" width="4.5" height="8" rx="1.2" fill="none" stroke="C" stroke-width="1.7"/><rect x="9.75" y="8" width="4.5" height="8" rx="1.2" fill="C" opacity="0.22" stroke="C" stroke-width="1.7"/><rect x="16" y="8" width="4.5" height="8" rx="1.2" fill="none" stroke="C" stroke-width="1.7"/>"#),
    ("ml/embed", r#"<path d="M4.5 15c2-6 4-6 6 0s4 6 6 0 2.5-4.5 3.5-3" fill="none" stroke="C" stroke-width="1.8" stroke-linecap="round"/><circle cx="6" cy="7" r="1.2" fill="C"/><circle cx="12" cy="7" r="1.2" fill="C"/><circle cx="18" cy="7" r="1.2" fill="C"/>"#),
    ("ml/attn", r#"<circle cx="6" cy="6.5" r="1.8" fill="C"/><circle cx="6" cy="12" r="1.8" fill="C"/><circle cx="6" cy="17.5" r="1.8" fill="C"/><circle cx="18" cy="8.5" r="2" fill="none" stroke="C" stroke-width="1.8"/><circle cx="18" cy="15.5" r="2" fill="none" stroke="C" stroke-width="1.8"/><path d="M7.8 6.8l8.2 1.5M7.8 12l8.2-3.2M7.8 12l8.2 3.2M7.8 17.2l8.2-1.5" stroke="C" stroke-width="1.3" opacity="0.85"/>"#),
    ("ml/norm", r#"<circle cx="9.5" cy="12" r="4.8" fill="none" stroke="C" stroke-width="1.8"/><path d="M9.5 9.4v5.2M6.9 12h5.2" stroke="C" stroke-width="1.7" stroke-linecap="round"/><path d="M16 16c1.5-1 2.2-2.5 2.8-5.5.4-1.8 1-2.5 1.7-2.5" fill="none" stroke="C" stroke-width="1.7" stroke-linecap="round"/>"#),
    ("ml/ffn", r#"<circle cx="6" cy="7" r="1.7" fill="none" stroke="C" stroke-width="1.7"/><circle cx="6" cy="17" r="1.7" fill="none" stroke="C" stroke-width="1.7"/><circle cx="12" cy="5.5" r="1.7" fill="C"/><circle cx="12" cy="12" r="1.7" fill="C"/><circle cx="12" cy="18.5" r="1.7" fill="C"/><circle cx="18" cy="12" r="1.8" fill="none" stroke="C" stroke-width="1.7"/><path d="M7.7 7l2.6-1.2M7.7 7l2.6 4.5M7.7 17l2.6-4.5M7.7 17l2.6 1.2M13.7 6l2.8 5M13.7 12h2.5M13.7 18l2.8-5" stroke="C" stroke-width="1.2" opacity="0.8"/>"#),
    ("ml/softmax", r#"<path d="M4.5 18.5h15" stroke="C" stroke-width="1.7" stroke-linecap="round"/><rect x="6" y="13" width="2.6" height="5.5" rx="0.8" fill="C" opacity="0.4"/><rect x="10.7" y="6" width="2.6" height="12.5" rx="0.8" fill="C"/><rect x="15.4" y="10.5" width="2.6" height="8" rx="0.8" fill="C" opacity="0.65"/>"#),

    // UML shapes
    ("uml/component", r#"<rect x="7" y="5" width="13" height="14" rx="1.5" fill="none" stroke="C" stroke-width="1.7"/><rect x="4" y="7.5" width="5.5" height="3" rx="0.6" fill="C" opacity="0.22" stroke="C" stroke-width="1.5"/><rect x="4" y="13.5" width="5.5" height="3" rx="0.6" fill="C" opacity="0.22" stroke="C" stroke-width="1.5"/>"#),
    ("uml/artifact", r#"<path d="M6.5 4.5h8l3.5 3.5v11.5h-11.5z" fill="none" stroke="C" stroke-width="1.7" stroke-linejoin="round"/><path d="M14.5 4.5v3.5h3.5" fill="none" stroke="C" stroke-width="1.5" stroke-linejoin="round"/><path d="M9.5 12h5M9.5 15.5h4" stroke="C" stroke-width="1.4" stroke-linecap="round"/>"#),
    ("uml/deployment", r#"<path d="M5 9.5l3.5-3.5h10.5v10.5l-3.5 3.5H5z" fill="none" stroke="C" stroke-width="1.7" stroke-linejoin="round"/><path d="M5 9.5h10.5v10.5M15.5 9.5L19 6" fill="none" stroke="C" stroke-width="1.5" stroke-linejoin="round"/>"#),
    ("uml/interface", r#"<circle cx="12" cy="9" r="4" fill="none" stroke="C" stroke-width="1.8"/><path d="M12 13v6.5" stroke="C" stroke-width="1.8" stroke-linecap="round"/>"#),
    ("uml/cylinder", r#"<ellipse cx="12" cy="7" rx="6.5" ry="2.6" fill="none" stroke="C" stroke-width="1.7"/><path d="M5.5 7v10c0 1.4 2.9 2.6 6.5 2.6s6.5-1.2 6.5-2.6V7" fill="none" stroke="C" stroke-width="1.7"/><path d="M5.5 12c0 1.4 2.9 2.6 6.5 2.6s6.5-1.2 6.5-2.6" fill="none" stroke="C" stroke-width="1.2" opacity="0.6"/>"#),
    ("uml/queue", r#"<rect x="4.5" y="7" width="15" height="10" rx="2" fill="none" stroke="C" stroke-width="1.7"/><path d="M9.5 7v10M14.5 7v10" stroke="C" stroke-width="1.5"/>"#),

    // Agent / AI workflow glyphs
    ("agent/bot", r#"<rect x="4.5" y="7.5" width="15" height="11" rx="3" fill="none" stroke="C" stroke-width="1.7"/><path d="M12 7.5V4.5M3 12v2M21 12v2M9.5 15.2h5" fill="none" stroke="C" stroke-width="1.6" stroke-linecap="round"/><circle cx="12" cy="3.8" r="1" fill="C"/><circle cx="9.2" cy="12" r="1.2" fill="C"/><circle cx="14.8" cy="12" r="1.2" fill="C"/>"#),
    ("agent/brain", r#"<path d="M12 5.5v13M12 6.8c-1.1-1.6-3.7-1.6-4.7-.1-1.6.4-2.5 2-2.1 3.6-1.1 1-1.2 2.8-.2 3.9-.2 1.7 1 3.2 2.7 3.4 1.1 1.1 3.2 1.1 4.3-.4M12 6.8c1.1-1.6 3.7-1.6 4.7-.1 1.6.4 2.5 2 2.1 3.6 1.1 1 1.2 2.8.2 3.9.2 1.7-1 3.2-2.7 3.4-1.1 1.1-3.2 1.1-4.3-.4" fill="none" stroke="C" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"/><path d="M9.5 10.2c-.9.3-1.5 1-1.5 1.8M14.5 10.2c.9.3 1.5 1 1.5 1.8M9.5 14.8c-.8-.1-1.4-.6-1.6-1.3M14.5 14.8c.8-.1 1.4-.6 1.6-1.3" fill="none" stroke="C" stroke-width="1.35" stroke-linecap="round"/>"#),
    ("agent/loop", r#"<path d="M6.2 9.2A6.6 6.6 0 0 1 17.6 8.3M17.8 14.8A6.6 6.6 0 0 1 6.4 15.7" fill="none" stroke="C" stroke-width="1.75" stroke-linecap="round"/><path d="M15.4 5.5l2.6 2.8-3.6.9M8.6 18.5L6 15.7l3.6-.9" fill="none" stroke="C" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/>"#),
    ("agent/doc", r#"<path d="M6.5 4h7.5l3.5 3.5V20h-11z" fill="none" stroke="C" stroke-width="1.7" stroke-linejoin="round"/><path d="M14 4v3.5h3.5" fill="none" stroke="C" stroke-width="1.5" stroke-linejoin="round"/><path d="M9 11.5h6M9 14.7h6M9 17.8h3.8" fill="none" stroke="C" stroke-width="1.45" stroke-linecap="round"/>"#),
    ("agent/check", r#"<circle cx="12" cy="12" r="8" fill="none" stroke="C" stroke-width="1.75"/><path d="M8.5 12.2l2.3 2.4 4.8-5.1" fill="none" stroke="C" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>"#),
    ("agent/git", r#"<circle cx="7" cy="6.5" r="2.1" fill="none" stroke="C" stroke-width="1.7"/><circle cx="7" cy="17.5" r="2.1" fill="none" stroke="C" stroke-width="1.7"/><circle cx="17" cy="9.5" r="2.1" fill="none" stroke="C" stroke-width="1.7"/><path d="M7 8.6v6.8M7 15.4c0-3 10-1.6 10-3.8" fill="none" stroke="C" stroke-width="1.7" stroke-linecap="round"/>"#),

    // Fallback
    ("generic", r#"<rect x="5" y="5" width="14" height="14" rx="3" fill="none" stroke="C" stroke-width="1.8"/><circle cx="12" cy="12" r="2.2" fill="C"/>"#),
];

fn lookup_official(key: &str) -> Option<&'static OfficialIcon> {
    OFFICIAL_ICONS
        .binary_search_by_key(&key, |(k, _)| *k)
        .ok()
        .map(|i| &OFFICIAL_ICONS[i].1)
}

fn lookup_glyph(key: &str) -> Option<&'static str> {
    ICON_GLYPHS.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
}

fn strip_url_origin(s: &str) -> &str {
    for prefix in ["https://", "http://"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            if let Some(slash) = rest.find('/') {
                return &rest[slash + 1..];
            }
            return rest;
        }
    }
    s
}

/// Normalize shorthand (`aws/alb`, `k8s/pod`) or Terrastruct URLs into a bundled icon key.
pub fn normalize_icon_key(raw: &str) -> String {
    if raw.is_empty() {
        return "generic".to_string();
    }
    let trimmed = raw.trim().to_lowercase();
    let cleaned = trimmed.strip_suffix(".svg").unwrap_or(&trimmed);
    if lookup_official(cleaned).is_some() || lookup_glyph(cleaned).is_some() {
        return cleaned.to_string();
    }

    let norm = strip_url_origin(cleaned);
    if norm.contains("aws") {
        if norm.contains("cloudfront") || norm.contains("cdn") {
            return "aws/cloudfront".to_string();
        }
        if norm.contains("alb") || norm.contains("elb") || norm.contains("load-balanc") {
            return "aws/alb".to_string();
        }
        if norm.contains("aurora") {
            return "aws/aurora".to_string();
        }
        if norm.contains("rds") || norm.contains("postgres") {
            return "aws/rds".to_string();
        }
        if norm.contains("dynamo") {
            return "aws/dynamodb".to_string();
        }
        if norm.contains("s3") || norm.contains("bucket") {
            return "aws/s3".to_string();
        }
        if norm.contains("eks") {
            return "aws/eks".to_string();
        }
        if norm.contains("lambda") {
            return "aws/lambda".to_string();
        }
        if norm.contains("ec2") {
            return "aws/ec2".to_string();
        }
        if norm.contains("sqs") || norm.contains("queue") {
            return "aws/sqs".to_string();
        }
        if norm.contains("waf") {
            return "aws/waf".to_string();
        }
        if norm.contains("kms") || norm.contains("key") {
            return "aws/kms".to_string();
        }
        if norm.contains("transit") || norm.contains("tgw") {
            return "aws/tgw".to_string();
        }
        return "aws/ec2".to_string();
    }
    if norm.contains("gcp") || norm.contains("google") {
        if norm.contains("bigquery") || norm.contains("bq") {
            return "gcp/bigquery".to_string();
        }
        if norm.contains("pubsub") || norm.contains("pub-sub") {
            return "gcp/pubsub".to_string();
        }
        if norm.contains("armor") {
            return "gcp/armor".to_string();
        }
        if norm.contains("run") {
            return "gcp/cloudrun".to_string();
        }
        if norm.contains("sql") {
            return "gcp/sql".to_string();
        }
        if norm.contains("storage") || norm.contains("gcs") {
            return "gcp/storage".to_string();
        }
        return "gcp/gke".to_string();
    }
    if norm.contains("azure") {
        if norm.contains("entra") || norm.contains("active-directory") || norm.contains("iam") {
            return "azure/entra".to_string();
        }
        if norm.contains("vault") || norm.contains("kv") {
            return "azure/keyvault".to_string();
        }
        if norm.contains("sentinel") || norm.contains("siem") {
            return "azure/sentinel".to_string();
        }
        if norm.contains("cosmos") {
            return "azure/cosmos".to_string();
        }
        if norm.contains("gateway") || norm.contains("appgw") {
            return "azure/appgw".to_string();
        }
        return "azure/aks".to_string();
    }
    if norm.contains("k8s") || norm.contains("kube") {
        if norm.contains("ingress") {
            return "k8s/ingress".to_string();
        }
        if norm.contains("deploy") {
            return "k8s/deploy".to_string();
        }
        if norm.contains("svc") || norm.contains("service") {
            return "k8s/svc".to_string();
        }
        if norm.contains("netpol") || norm.contains("np") || norm.contains("policy") {
            return "k8s/np".to_string();
        }
        if norm.contains("cluster") {
            return "k8s/cluster".to_string();
        }
        if norm.contains("pvc") || norm.contains("vol") {
            return "k8s/pvc".to_string();
        }
        if norm.contains("configmap") || norm.contains("/cm") {
            return "k8s/cm".to_string();
        }
        if norm.contains("secret") {
            return "k8s/secret".to_string();
        }
        return "k8s/pod".to_string();
    }
    "generic".to_string()
}

pub fn is_official_icon(icon_key: &str) -> bool {
    let norm = normalize_icon_key(icon_key);
    lookup_official(&norm).is_some()
}

pub fn get_official_icon(icon_key: &str) -> Option<&'static OfficialIcon> {
    let norm = normalize_icon_key(icon_key);
    lookup_official(&norm)
}

pub fn get_provider_style(icon_key: &str) -> ProviderStyle {
    let norm = normalize_icon_key(icon_key);
    let prefix = norm.split('/').next().unwrap_or("generic");
    PROVIDERS
        .iter()
        .find(|(k, _)| *k == prefix)
        .map(|(_, v)| *v)
        .unwrap_or_else(|| PROVIDERS.last().unwrap().1)
}

pub fn resolve_node_icon_key(icon_key: &str, shape: &str, stereotype: &str) -> String {
    if !icon_key.trim().is_empty() {
        return icon_key.to_string();
    }
    let st = stereotype.trim().to_ascii_lowercase();
    if st == "interface" {
        return "uml/interface".to_string();
    }
    match shape {
        "component" => "uml/component",
        "artifact" => "uml/artifact",
        "deployment" => "uml/deployment",
        "cylinder" => "uml/cylinder",
        "queue" => "uml/queue",
        "circle" => {
            if !st.is_empty() {
                "uml/interface"
            } else {
                "generic"
            }
        }
        _ => "generic",
    }
    .to_string()
}

pub fn icon_sub_label(icon_key: &str, shape: &str, stereotype: &str) -> String {
    let st = stereotype.trim();
    if !st.is_empty() {
        return format!("«{st}»");
    }
    if icon_key.is_empty() {
        return match shape {
            "cylinder" => "database",
            "queue" => "queue",
            "diamond" => "decision",
            "component" => "«component»",
            "artifact" => "«artifact»",
            "deployment" => "«node»",
            _ => "",
        }
        .to_string();
    }
    let norm = normalize_icon_key(icon_key);
    let mut parts = norm.splitn(2, '/');
    let prov = parts.next().unwrap_or("generic");
    let name = parts.next();
    let tag = PROVIDERS
        .iter()
        .find(|(k, _)| *k == prov)
        .map(|(_, v)| v.tag)
        .unwrap_or("Node");
    match name {
        Some(n) if !n.is_empty() => format!("{tag} · {n}"),
        _ => tag.to_string(),
    }
}

pub fn get_icon_svg_body(icon_key: &str, color: &str) -> String {
    let norm = normalize_icon_key(icon_key);
    if let Some(official) = lookup_official(&norm) {
        return official.inner.to_string();
    }
    let template = lookup_glyph(&norm)
        .or_else(|| lookup_glyph("generic"))
        .unwrap_or("");
    template.replace('C', color)
}

pub fn build_icon_svg_markup(
    icon_key: &str,
    color: &str,
    x: f32,
    y: f32,
    size: f32,
) -> String {
    let norm = normalize_icon_key(icon_key);
    if let Some(official) = lookup_official(&norm) {
        return format!(
            r#"<svg x="{x:.1}" y="{y:.1}" width="{size:.1}" height="{size:.1}" viewBox="{}">{}</svg>"#,
            official.view_box, official.inner
        );
    }
    let body = get_icon_svg_body(&norm, color);
    let scale = size / 24.0;
    format!(r#"<g transform="translate({x:.1} {y:.1}) scale({scale:.3})">{body}</g>"#)
}

pub fn get_icon_full_svg(icon_key: &str, color: &str) -> String {
    let norm = normalize_icon_key(icon_key);
    if let Some(official) = lookup_official(&norm) {
        return official.full_svg.to_string();
    }
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48" viewBox="0 0 24 24">{}</svg>"#,
        get_icon_svg_body(&norm, color)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn resolves_shorthand_and_terrastruct_urls() {
        assert_eq!(normalize_icon_key("aws/alb"), "aws/alb");
        assert_eq!(normalize_icon_key("gcp/bigquery"), "gcp/bigquery");
        assert_eq!(normalize_icon_key("azure/entra"), "azure/entra");
        assert_eq!(normalize_icon_key("k8s/pod"), "k8s/pod");
        assert_eq!(
            normalize_icon_key("https://icons.terrastruct.com/aws/Database/Amazon-RDS.svg"),
            "aws/rds"
        );
        assert_eq!(
            normalize_icon_key(
                "https://icons.terrastruct.com/gcp/Products%20and%20services/BigQuery.svg"
            ),
            "gcp/bigquery"
        );
        assert_eq!(
            normalize_icon_key("https://icons.terrastruct.com/azure/Security/Key-Vault.svg"),
            "azure/keyvault"
        );
        assert!(get_icon_svg_body("ml/attn", "#7C3AED").contains("#7C3AED"));
        assert!(get_icon_svg_body("uml/component", "#4338CA").contains("#4338CA"));
        assert!(get_icon_svg_body("uml/deployment", "#4338CA").contains("#4338CA"));
        for k in [
            "agent/bot",
            "agent/brain",
            "agent/loop",
            "agent/doc",
            "agent/check",
            "agent/git",
        ] {
            assert_eq!(normalize_icon_key(k), k);
            assert!(get_icon_svg_body(k, "#4F46E5").contains("#4F46E5"));
        }
    }

    #[test]
    fn official_icons_are_sorted_and_have_unique_namespaced_ids() {
        assert_eq!(OFFICIAL_ICONS.len(), 35);
        for w in OFFICIAL_ICONS.windows(2) {
            assert!(
                w[0].0 < w[1].0,
                "OFFICIAL_ICONS not strictly sorted: {} >= {}",
                w[0].0,
                w[1].0
            );
        }

        let required = [
            "azure/entra",
            "azure/aks",
            "azure/keyvault",
            "azure/sentinel",
            "aws/cloudfront",
            "aws/alb",
            "gcp/gke",
            "k8s/pod",
        ];
        for key in required {
            assert!(is_official_icon(key), "missing official icon {key}");
            let ico = get_official_icon(key).unwrap();
            assert!(!ico.view_box.is_empty());
            assert!(ico.full_svg.contains(r#"xmlns="http://www.w3.org/2000/svg""#));
        }

        let mut seen_ids = HashSet::new();
        for &(key, ico) in OFFICIAL_ICONS {
            let mut rest = ico.inner;
            while let Some(pos) = rest.find("id=\"") {
                let after = &rest[pos + 4..];
                if let Some(end) = after.find('"') {
                    let id = &after[..end];
                    assert!(
                        id.starts_with("ico_"),
                        "SVG id {id:?} in {key} does not start with ico_"
                    );
                    assert!(
                        seen_ids.insert(id.to_string()),
                        "Duplicate SVG id {id:?} in {key}"
                    );
                    rest = &after[end + 1..];
                } else {
                    break;
                }
            }
        }
        assert!(!seen_ids.is_empty());
    }
}
