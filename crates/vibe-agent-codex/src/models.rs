//! 只读探测。绝不把 config/read 原文、提供方凭据或 CLI 报错转发到网页。
use super::history::Reader;
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::path::Path;
use vibe_agent_api::{ModelCatalog, Options, array, str_at};

fn configured(config: &Value) -> ModelCatalog {
    let mut catalog = ModelCatalog::default();
    let profiles = &config["profiles"];
    let selected = &profiles[str_at(config, "profile")];
    let setting = |key: &str| selected[key].as_str().or_else(|| config[key].as_str());
    if let Some(model) = setting("model") {
        catalog.add(model, None);
        catalog.default_model = catalog.models.first().map(|entry| entry.model.clone());
    }
    catalog.default_effort = setting("model_reasoning_effort")
        .filter(|s| Options::supports_effort("codex", s))
        .map(String::from);
    // 选模型不会切换供应商、审批或沙箱，避免列出需要另一条路由的配置。
    if let Some(profiles) = profiles.as_object() {
        for profile in profiles.values() {
            let provider = profile["model_provider"]
                .as_str()
                .or_else(|| config["model_provider"].as_str());
            if provider == setting("model_provider") {
                catalog.add(str_at(profile, "model"), None);
            }
        }
    }
    catalog
}

pub(super) fn add_page(catalog: &mut ModelCatalog, data: &Value) {
    for entry in array(data) {
        if entry["hidden"] == true {
            continue;
        }
        let model = str_at(entry, "model").trim();
        let efforts = entry["supportedReasoningEfforts"].as_array().map(|items| {
            items
                .iter()
                .map(|item| str_at(item, "reasoningEffort"))
                .filter(|s| Options::supports_effort("codex", s))
                .map(String::from)
                .collect()
        });
        catalog.add(model, efforts);
        let Some(info) = catalog.models.iter_mut().find(|m| m.model == model) else {
            continue;
        };
        if let Some(effort) = entry["defaultReasoningEffort"]
            .as_str()
            .filter(|s| Options::supports_effort("codex", s))
        {
            info.default_effort = Some(effort.to_owned());
        }
        if catalog.default_model.is_none() && entry["isDefault"] == true {
            catalog.default_model = Some(model.to_owned());
        }
    }
}

// 分页合并后再计算，避免将第一页默认模型的强度当成其余模型的配置值。
fn resolve_efforts(catalog: &mut ModelCatalog) {
    let configured = catalog.default_effort.take();
    for info in &mut catalog.models {
        let supported = |effort: &&String| {
            info.efforts
                .as_ref()
                .is_none_or(|levels| levels.contains(effort))
        };
        info.default_effort = configured
            .as_ref()
            .filter(supported)
            .or_else(|| info.default_effort.as_ref().filter(supported))
            .cloned();
        if catalog.default_model.as_ref() == Some(&info.model) {
            catalog.default_effort = info.default_effort.clone();
        }
    }
}

pub async fn models(program: &str, cwd: &Path) -> Result<ModelCatalog> {
    let mut reader = Reader::spawn_in(program, Some(cwd)).await?;
    let mut result = match reader
        .call("config/read", json!({"cwd":cwd,"excludeOrigins":true}))
        .await
    {
        Ok(reply) => configured(&reply["config"]),
        Err(_) => ModelCatalog::default(),
    };
    let mut params = json!({"limit":100});
    for _ in 0..8 {
        let Ok(page) = reader.call("model/list", params.clone()).await else {
            break;
        };
        add_page(&mut result, &page["data"]);
        let next = &page["nextCursor"];
        if !next.is_string() || *next == params["cursor"] || result.models.len() >= 256 {
            break;
        }
        params["cursor"] = next.clone();
    }
    ensure!(!result.models.is_empty(), "Codex 没有返回模型");
    resolve_efforts(&mut result);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_config_and_visible_models_without_disclosing_other_settings() {
        let mut catalog = configured(&json!({
            "model":"local", "model_provider":"local", "model_reasoning_effort":"high",
            "model_providers":{"local":{"env_key":"private"}},
            "profiles":{"a":{"model":"other"},"b":{"model":"private","model_provider":"remote"}}
        }));
        add_page(
            &mut catalog,
            &json!([
                {"model":"local","supportedReasoningEfforts":[{"reasoningEffort":"high"},{"reasoningEffort":"private"}]},
                {"model":"private","hidden":true}, {"model":"-bad"}, {"model":"ok","isDefault":true}
            ]),
        );
        resolve_efforts(&mut catalog);
        assert_eq!(
            json!(catalog),
            json!({
                "defaultModel":"local","defaultEffort":"high",
                "models":[
                    {"model":"local","efforts":["high"],"defaultEffort":"high"},
                    {"model":"other","efforts":null,"defaultEffort":"high"},
                    {"model":"ok","efforts":null,"defaultEffort":"high"}
                ]
            })
        );
    }

    #[test]
    fn each_model_keeps_its_own_default_across_pages() {
        for (setting, expected) in [(None, "low"), (Some("high"), "high")] {
            let mut catalog = configured(&json!({"model_reasoning_effort":setting}));
            add_page(
                &mut catalog,
                &json!([
                    {"model":"first","isDefault":true,"defaultReasoningEffort":"low"}
                ]),
            );
            add_page(
                &mut catalog,
                &json!([
                    {"model":"second","defaultReasoningEffort":"medium"},
                    {"model":"limited","defaultReasoningEffort":"medium",
                     "supportedReasoningEfforts":[{"reasoningEffort":"medium"}]},
                    {"model":"off","defaultReasoningEffort":"high","supportedReasoningEfforts":[]}
                ]),
            );
            resolve_efforts(&mut catalog);
            assert_eq!(catalog.default_effort.as_deref(), Some(expected));
            assert_eq!(catalog.models[0].default_effort.as_deref(), Some(expected));
            assert_eq!(
                catalog.models[1].default_effort.as_deref(),
                setting.or(Some("medium"))
            );
            assert_eq!(catalog.models[2].default_effort.as_deref(), Some("medium"));
            assert_eq!(catalog.models[3].default_effort, None);
        }
    }
}
