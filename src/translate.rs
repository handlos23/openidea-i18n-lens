//! Explicit, user-initiated machine translation through a DeepL-compatible endpoint.
//! No request is made by indexing, completion, diagnostics or table rendering.

use openidea_plugin::{Error, HttpRequest, host};

const DEFAULT_ENDPOINT: &str = "https://api-free.deepl.com/v2/translate";
const SECRET_NAME: &str = "deepl-api-key";

pub fn configured() -> bool {
    host::secret_is_set(SECRET_NAME)
}

pub fn translate(text: &str, target_locale: &str) -> Result<String, Error> {
    if text.trim().is_empty() {
        return Ok(String::new());
    }
    let endpoint = host::setting_string("machineTranslationEndpoint")
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_ENDPOINT.to_owned());
    let target_lang = deepl_target(target_locale);
    let body = serde_json::json!({
        "text": [text],
        "target_lang": target_lang,
    })
    .to_string();
    let mut request = HttpRequest::post(&endpoint, body.into_bytes())
        .header("Content-Type", "application/json")
        .header(
            "Authorization",
            &format!("DeepL-Auth-Key {{{{secret:{SECRET_NAME}}}}}"),
        );
    request.timeout_ms = Some(20_000);
    let response = host::fetch(&request)?;
    if !(200..300).contains(&response.status) {
        return Err(Error::Failed(format!(
            "translation endpoint returned HTTP {}",
            response.status
        )));
    }
    parse_response(&response.text())
}

fn parse_response(body: &str) -> Result<String, Error> {
    let value: serde_json::Value = serde_json::from_str(body)
        .map_err(|_| Error::Failed("translation response was not valid JSON".into()))?;
    value
        .get("translations")
        .and_then(|translations| translations.get(0))
        .and_then(|translation| translation.get("text"))
        .and_then(|text| text.as_str())
        .map(str::to_owned)
        .ok_or_else(|| {
            Error::Failed("translation response did not contain translations[0].text".into())
        })
}

fn deepl_target(locale: &str) -> String {
    let normalized = locale.replace('_', "-");
    let lower = normalized.to_ascii_lowercase();
    let language = lower.split('-').next().unwrap_or(&lower);
    match lower.as_str() {
        "en" | "en-us" => "EN-US".into(),
        "en-gb" => "EN-GB".into(),
        "pt" | "pt-br" => "PT-BR".into(),
        "pt-pt" => "PT-PT".into(),
        "zh-tw" | "zh-hk" | "zh-hant" => "ZH-HANT".into(),
        "zh" | "zh-cn" | "zh-sg" | "zh-hans" => "ZH-HANS".into(),
        _ => language.to_ascii_uppercase(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_common_locales_to_deepl_targets() {
        assert_eq!(deepl_target("en"), "EN-US");
        assert_eq!(deepl_target("en_GB"), "EN-GB");
        assert_eq!(deepl_target("pt_BR"), "PT-BR");
        assert_eq!(deepl_target("zh-CN"), "ZH-HANS");
        assert_eq!(deepl_target("zh_TW"), "ZH-HANT");
        assert_eq!(deepl_target("ja-JP"), "JA");
    }

    #[test]
    fn reads_first_translation() {
        assert_eq!(
            parse_response(r#"{"translations":[{"text":"保存"}]}"#).unwrap(),
            "保存"
        );
        assert!(parse_response("{}").is_err());
    }
}
