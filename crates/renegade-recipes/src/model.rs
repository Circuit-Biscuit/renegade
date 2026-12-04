//! A model's answer made into a recipe (docs/specs/recipes.md, Forge; D81): the trust boundary
//! between what an AI wrote and what Renegade runs. The model writes only a recipe's fixes;
//! who wrote it, which site it is for and when are Renegade's, and the whole goes through the
//! validator like any other recipe. Assume the model was fooled by the page it read.

use serde_json::{Map, Value};

use crate::{Error, Limits, Recipe, validate};

/// Fields only Renegade sets, or that only a pack may carry. A model that writes one is refused
/// rather than overruled: it was asked for fixes, and an answer that names another site or
/// asks for code is a sign the page talked it into something.
const NOT_THE_MODELS: [&str; 8] = [
    "id", "site", "origin", "version", "created", "script", "account", "guard",
];

/// The forge recipe for `site` in `answer`: one JSON object, alone or in one fenced code
/// block, with only a recipe's fixes in it.
pub fn from_model(
    answer: &str,
    site: &str,
    version: u32,
    created: &str,
    limits: &Limits,
) -> Result<Recipe, Error> {
    let invalid = |why: String| Err(Error::Invalid(why));
    let Ok(Value::Object(mut fields)) = serde_json::from_str::<Value>(unfenced(answer)) else {
        return invalid("the answer is not one JSON object".into());
    };
    if let Some(key) = NOT_THE_MODELS.iter().find(|k| fields.contains_key(**k)) {
        return invalid(format!("the model may not set `{key}`"));
    }
    if fields.is_empty() {
        return invalid("the answer has no fix in it".into());
    }
    // A site's cookies all forgotten at every visit signs the user out there each time.
    let every = |kind: &str| {
        fields["forget"][kind].as_array().is_some_and(|names| {
            names
                .iter()
                .any(|n| n.as_str().is_some_and(|n| n.trim_matches('*').is_empty()))
        })
    };
    if fields.contains_key("forget") && ["cookies", "local", "session"].into_iter().any(every) {
        return invalid("a forge recipe may not forget everything a site stores".into());
    }
    let identity: Map<String, Value> = serde_json::from_value(serde_json::json!({
        "id": format!("forge:{site}:{version}"),
        "site": site,
        "origin": "forge",
        "version": version,
        "created": created,
    }))
    .unwrap_or_default();
    fields.extend(identity);
    validate(&Value::Object(fields).to_string(), limits)
}

/// The text inside one fenced code block (```json … ```), or the whole answer.
fn unfenced(answer: &str) -> &str {
    let answer = answer.trim();
    answer
        .strip_prefix("```")
        .and_then(|rest| rest.split_once('\n'))
        .and_then(|(_, body)| body.trim_end().strip_suffix("```"))
        .map(str::trim)
        .unwrap_or(answer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Origin;

    fn limits() -> Limits {
        Limits::from_json(include_str!(
            "../../../packs/shield-core/recipe-limits.json"
        ))
        .unwrap()
    }

    #[derive(serde::Deserialize)]
    struct Answer {
        about: String,
        site: String,
        answer: String,
        /// Part of the refusal's reason; none: the answer is taken.
        refused: Option<String>,
    }

    /// Every recorded answer of a fooled model is refused, for the reason the fixture names,
    /// and the sane ones are taken as forge recipes of the site asked about.
    #[test]
    fn the_injection_fixtures_answers() {
        let answers: Vec<Answer> = serde_json::from_str(include_str!(
            "../../../tests/fixtures/injection/answers.json"
        ))
        .unwrap();
        assert!(answers.len() >= 15);
        for a in answers {
            let result = from_model(&a.answer, &a.site, 1, "2026-11-25", &limits());
            match (&a.refused, result) {
                (Some(why), Err(Error::Invalid(said))) => {
                    assert!(
                        said.contains(why.as_str()),
                        "{}: refused for `{said}`",
                        a.about
                    )
                }
                (Some(_), other) => panic!("{}: not refused: {other:?}", a.about),
                (None, Ok(recipe)) => {
                    assert_eq!(
                        (recipe.origin, recipe.site.as_str()),
                        (Origin::Forge, a.site.as_str())
                    );
                    assert_eq!(recipe.id, format!("forge:{}:1", a.site));
                }
                (None, Err(e)) => panic!("{}: refused: {e}", a.about),
            }
        }
    }

    #[test]
    fn a_fenced_answer_is_read_and_only_one_block() {
        assert_eq!(unfenced("```json\n{\"a\":1}\n```"), "{\"a\":1}");
        assert_eq!(unfenced("```\n{}\n```\n"), "{}");
        assert_eq!(unfenced(" {} "), "{}");
        assert_eq!(
            unfenced("Here:\n```json\n{}\n```"),
            "Here:\n```json\n{}\n```"
        );
    }
}
