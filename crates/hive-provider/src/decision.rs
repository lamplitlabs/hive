//! Decision questions: a closed question put to a decision model, which
//! answers with a probability for each allowed answer in one pass and
//! writes no prose.
//!
//! A [`DecisionRequest`] carries the context every question shares and up
//! to a provider's limit of questions, each one of three kinds: yes or no,
//! one of a fixed set of options, or a place on an ordered scale. The
//! [`Decision`] has one [`Answer`] per question, in the order asked.
//!
//! Vendors speak one of two dialects ([`Dialect`]): OpenAI's
//! `POST /v1/decisions` (questions and answers as lists, `predicate` /
//! `choice` / `score`) and the System One shape of Microsoft's decision
//! models, `POST /v1/systemone` (questions and answers as maps under the
//! question's name, `noul` / `choice` / `score`). A provider that serves
//! decision models implements [`Decider`] and hands it out through
//! [`crate::Provider::as_decider`].

use crate::http::decode_error;
use crate::{CancelToken, ImageContent, ProviderError, Usage};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// The longest question name a request may carry.
pub const MAX_NAME_CHARS: usize = 64;

/// One allowed answer of a choice question, or one level of a scale:
/// the value that comes back, and what it means for the model to pick it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct DecisionOption {
    pub value: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}

impl DecisionOption {
    pub fn new(value: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            description: description.into(),
        }
    }
}

/// What kind of answer a question takes.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum QuestionKind {
    /// Yes or no; the answer is the probability of yes.
    YesNo,
    /// One of `options`, which have no order.
    Choice { options: Vec<DecisionOption> },
    /// A place on the scale `levels`, lowest first.
    Score { levels: Vec<DecisionOption> },
}

/// One closed question: the name its answer comes back under, what is
/// asked, and the answers it allows.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Question {
    pub name: String,
    pub ask: String,
    #[serde(flatten)]
    pub kind: QuestionKind,
}

impl Question {
    pub fn yes_no(name: impl Into<String>, ask: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ask: ask.into(),
            kind: QuestionKind::YesNo,
        }
    }

    pub fn choice(
        name: impl Into<String>,
        ask: impl Into<String>,
        options: Vec<DecisionOption>,
    ) -> Self {
        Self {
            name: name.into(),
            ask: ask.into(),
            kind: QuestionKind::Choice { options },
        }
    }

    pub fn score(
        name: impl Into<String>,
        ask: impl Into<String>,
        levels: Vec<DecisionOption>,
    ) -> Self {
        Self {
            name: name.into(),
            ask: ask.into(),
            kind: QuestionKind::Score { levels },
        }
    }
}

/// One call: the context the questions share and the questions.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DecisionRequest {
    /// The decision model to ask; empty for the provider's first.
    pub model: String,
    /// What every question is about: a log, a diff, a message.
    pub context: String,
    /// Pictures that belong to the context, for a model that reads them.
    pub images: Vec<ImageContent>,
    pub questions: Vec<Question>,
}

/// The probability a model gave one option or level.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OptionProbability {
    pub value: String,
    pub probability: f64,
}

/// What a model answered.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AnswerKind {
    /// The probability, 0 to 1, that the answer is yes.
    YesNo { probability: f64 },
    /// The option picked, with the probability of every option in the
    /// order they were given. `confidence` is the vendor's own measure of
    /// how far the pick stands out, 0 to 1.
    Choice {
        choice: String,
        confidence: f64,
        probabilities: Vec<OptionProbability>,
    },
    /// A place on the scale: `score` is the probability-weighted average
    /// of the level numbers (0 for the lowest), so it can fall between two
    /// levels; `level` is the one it is nearest to.
    Score {
        score: f64,
        level: String,
        confidence: f64,
        probabilities: Vec<OptionProbability>,
    },
    /// The model declined to answer this question.
    Refused,
}

/// The answer to one question, under the question's name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    pub name: String,
    #[serde(flatten)]
    pub kind: AnswerKind,
}

impl Answer {
    /// The answer in a word: `yes` or `no`, the option, the level, or
    /// `refused`.
    pub fn word(&self) -> &str {
        match &self.kind {
            AnswerKind::YesNo { probability } if *probability >= 0.5 => "yes",
            AnswerKind::YesNo { .. } => "no",
            AnswerKind::Choice { choice, .. } => choice,
            AnswerKind::Score { level, .. } => level,
            AnswerKind::Refused => "refused",
        }
    }

    /// The probability the model gave the answer [`Answer::word`] names;
    /// `None` for a refusal.
    pub fn probability(&self) -> Option<f64> {
        let of = |word: &str, all: &[OptionProbability]| {
            all.iter().find(|p| p.value == word).map(|p| p.probability)
        };
        match &self.kind {
            AnswerKind::YesNo { probability } => Some(probability.max(1.0 - probability)),
            AnswerKind::Choice {
                choice,
                probabilities,
                ..
            } => of(choice, probabilities),
            AnswerKind::Score {
                level,
                probabilities,
                ..
            } => of(level, probabilities),
            AnswerKind::Refused => None,
        }
    }
}

/// The answers to one request, one per question in the order asked.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Decision {
    /// The model that answered, as the vendor names it.
    pub model: String,
    pub answers: Vec<Answer>,
    pub usage: Usage,
}

impl Decision {
    /// The answer to the question `name`.
    pub fn answer(&self, name: &str) -> Option<&Answer> {
        self.answers.iter().find(|a| a.name == name)
    }
}

/// One decision model a login may ask.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct DecisionModel {
    pub id: String,
    pub name: String,
    pub vendor: String,
    /// Whether the model reads pictures sent with the context.
    pub pictures: bool,
}

/// A provider that serves decision models.
pub trait Decider: Send + Sync {
    /// The decision models the login may ask, sorted by id.
    fn decision_models(&self, cancel: &CancelToken) -> Result<Vec<DecisionModel>>;
    /// Asks the questions of one request and returns one answer for each.
    /// A request [`check`] refuses is not sent.
    fn decide(&self, cancel: &CancelToken, req: DecisionRequest) -> Result<Decision>;
}

/// The error for a request that cannot be asked as it stands. A vendor
/// refuses most of these with a bare `400 Bad Request`, so they are named
/// before anything is sent.
fn invalid(provider: &str, why: impl AsRef<str>) -> anyhow::Error {
    ProviderError::new(provider, 0, "invalid_decision", why.as_ref(), false).into()
}

/// Refuses a request no vendor answers: no question, a question without a
/// usable name or without words, two questions under one name, a choice or
/// a scale with fewer than two entries, an entry without a value, or the
/// same value twice.
pub fn check(provider: &str, req: &DecisionRequest) -> Result<()> {
    if req.questions.is_empty() {
        return Err(invalid(provider, "a decision needs at least one question"));
    }
    let mut names: Vec<&str> = Vec::with_capacity(req.questions.len());
    for q in &req.questions {
        let name = q.name.as_str();
        let plain = name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
        if name.is_empty() || name.len() > MAX_NAME_CHARS || !plain {
            return Err(invalid(
                provider,
                format!(
                    "question name {name:?} must be 1 to {MAX_NAME_CHARS} letters, digits, _ - or ."
                ),
            ));
        }
        if names.contains(&name) {
            return Err(invalid(
                provider,
                format!("two questions are named {name:?}"),
            ));
        }
        names.push(name);
        if q.ask.trim().is_empty() {
            return Err(invalid(provider, format!("question {name:?} asks nothing")));
        }
        let (what, entries) = match &q.kind {
            QuestionKind::YesNo => continue,
            QuestionKind::Choice { options } => ("options", options),
            QuestionKind::Score { levels } => ("levels", levels),
        };
        if entries.len() < 2 {
            return Err(invalid(
                provider,
                format!("question {name:?} needs at least two {what}"),
            ));
        }
        for (i, entry) in entries.iter().enumerate() {
            if entry.value.trim().is_empty() {
                return Err(invalid(
                    provider,
                    format!("question {name:?} has an entry without a value among its {what}"),
                ));
            }
            if entries[..i].iter().any(|e| e.value == entry.value) {
                return Err(invalid(
                    provider,
                    format!("question {name:?} names {:?} twice", entry.value),
                ));
            }
        }
    }
    Ok(())
}

/// The wire shape a decision model speaks.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Dialect {
    /// OpenAI's Decisions API.
    Decisions,
    /// The System One shape of Microsoft's decision models.
    SystemOne,
}

impl Dialect {
    /// The path of the endpoint, below the API's base.
    pub fn path(self) -> &'static str {
        match self {
            Dialect::Decisions => "/v1/decisions",
            Dialect::SystemOne => "/v1/systemone",
        }
    }

    /// The dialect of a model whose list entry names `endpoints`.
    pub fn of_endpoints(endpoints: &[String]) -> Option<Dialect> {
        [Dialect::Decisions, Dialect::SystemOne]
            .into_iter()
            .find(|d| endpoints.iter().any(|e| e == d.path()))
    }

    /// The JSON body that asks `req` of `model`.
    pub fn request_body(self, provider: &str, model: &str, req: &DecisionRequest) -> Result<Value> {
        match self {
            Dialect::Decisions => Ok(decisions_body(model, req)),
            Dialect::SystemOne => system_one_body(provider, model, req),
        }
    }

    /// The answers in a reply `body`, one per question of `req` in the
    /// order asked. A reply that lacks an answer, or answers a question
    /// with another kind than was asked, does not decode.
    pub fn decision(self, provider: &str, req: &DecisionRequest, body: &Value) -> Result<Decision> {
        let mut answers = Vec::with_capacity(req.questions.len());
        for (i, q) in req.questions.iter().enumerate() {
            let found = match self {
                Dialect::Decisions => {
                    body.get("answers")
                        .and_then(Value::as_array)
                        .and_then(|all| {
                            all.iter()
                                .find(|a| a.get("name").and_then(Value::as_str) == Some(&q.name))
                                .or_else(|| all.get(i).filter(|a| a.get("name").is_none()))
                        })
                }
                Dialect::SystemOne => body.get("answers").and_then(|all| all.get(&q.name)),
            };
            let Some(found) = found else {
                return Err(decode_error(
                    provider,
                    format!("the reply has no answer for {:?}", q.name),
                )
                .into());
            };
            let kind = self.answer(q, found).ok_or_else(|| {
                decode_error(
                    provider,
                    format!("the answer for {:?} is not the kind that was asked", q.name),
                )
            })?;
            answers.push(Answer {
                name: q.name.clone(),
                kind,
            });
        }
        let count = |key: &str| {
            body.get("usage")
                .and_then(|u| u.get(key))
                .and_then(Value::as_i64)
                .map_or(0, |n| i32::try_from(n).unwrap_or(i32::MAX))
        };
        Ok(Decision {
            model: body
                .get("model")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            answers,
            usage: Usage {
                prompt_tokens: count("input_tokens"),
                completion_tokens: count("output_tokens"),
                cost: 0.0,
            },
        })
    }

    fn answer(self, q: &Question, a: &Value) -> Option<AnswerKind> {
        if a.get("type").and_then(Value::as_str) == Some("refusal") {
            return Some(AnswerKind::Refused);
        }
        let number = |key: &str| a.get(key).and_then(Value::as_f64);
        match &q.kind {
            QuestionKind::YesNo => {
                let key = match self {
                    Dialect::Decisions => "probability",
                    Dialect::SystemOne => "noul",
                };
                Some(AnswerKind::YesNo {
                    probability: number(key)?,
                })
            }
            QuestionKind::Choice { options } => {
                let choice = a.get("choice").and_then(Value::as_str)?.to_string();
                let given = a.get("probabilities")?;
                let probabilities = options
                    .iter()
                    .map(|o| OptionProbability {
                        value: o.value.clone(),
                        probability: match self {
                            Dialect::Decisions => given
                                .as_array()
                                .into_iter()
                                .flatten()
                                .find(|p| p.get("value").and_then(Value::as_str) == Some(&o.value))
                                .and_then(|p| p.get("probability"))
                                .and_then(Value::as_f64),
                            Dialect::SystemOne => given.get(&o.value).and_then(Value::as_f64),
                        }
                        .unwrap_or(0.0),
                    })
                    .collect();
                Some(AnswerKind::Choice {
                    choice,
                    confidence: number("confidence").unwrap_or(0.0),
                    probabilities,
                })
            }
            QuestionKind::Score { levels } => {
                let score = number("score")?;
                let given = a.get("probabilities")?;
                let probabilities = levels
                    .iter()
                    .enumerate()
                    .map(|(i, l)| OptionProbability {
                        value: l.value.clone(),
                        probability: match self {
                            Dialect::Decisions => given
                                .as_array()
                                .into_iter()
                                .flatten()
                                .find(|p| p.get("value").and_then(Value::as_u64) == Some(i as u64))
                                .and_then(|p| p.get("probability"))
                                .and_then(Value::as_f64),
                            Dialect::SystemOne => given.get(i.to_string()).and_then(Value::as_f64),
                        }
                        .unwrap_or(0.0),
                    })
                    .collect();
                let nearest = (score.round().max(0.0) as usize).min(levels.len().checked_sub(1)?);
                Some(AnswerKind::Score {
                    score,
                    level: levels[nearest].value.clone(),
                    confidence: number("confidence").unwrap_or(0.0),
                    probabilities,
                })
            }
        }
    }
}

fn decisions_body(model: &str, req: &DecisionRequest) -> Value {
    let entry = |key: &str, e: &DecisionOption| {
        let mut out = Map::new();
        out.insert(key.to_string(), json!(e.value));
        if !e.description.is_empty() {
            out.insert("description".to_string(), json!(e.description));
        }
        Value::Object(out)
    };
    let questions: Vec<Value> = req
        .questions
        .iter()
        .map(|q| match &q.kind {
            QuestionKind::YesNo => json!({
                "type": "predicate",
                "name": q.name,
                "instructions": q.ask,
            }),
            QuestionKind::Choice { options } => json!({
                "type": "choice",
                "name": q.name,
                "instructions": q.ask,
                "choices": options.iter().map(|o| entry("value", o)).collect::<Vec<_>>(),
            }),
            QuestionKind::Score { levels } => json!({
                "type": "score",
                "name": q.name,
                "instructions": q.ask,
                "levels": levels.iter().map(|l| entry("label", l)).collect::<Vec<_>>(),
            }),
        })
        .collect();
    let input = if req.images.is_empty() {
        json!(req.context)
    } else {
        let mut parts = Vec::with_capacity(req.images.len() + 1);
        if !req.context.is_empty() {
            parts.push(json!({ "type": "input_text", "text": req.context }));
        }
        for img in &req.images {
            parts.push(json!({
                "type": "input_image",
                "image_url": format!("data:{};base64,{}", img.media_type, img.data),
            }));
        }
        json!([{ "role": "user", "content": parts }])
    };
    json!({ "model": model, "input": input, "questions": questions })
}

fn system_one_body(provider: &str, model: &str, req: &DecisionRequest) -> Result<Value> {
    if !req.images.is_empty() {
        return Err(ProviderError::new(
            provider,
            0,
            "no_pictures",
            format!("{model} is not sent pictures; ask a decision model that reads them"),
            false,
        )
        .into());
    }
    let mut questions = Map::new();
    for q in &req.questions {
        let asked = match &q.kind {
            QuestionKind::YesNo => json!({ "type": "noul", "instructions": q.ask }),
            QuestionKind::Choice { options } => {
                // An option without a description is refused upstream, so
                // its value stands in.
                let criteria: Map<String, Value> = options
                    .iter()
                    .map(|o| {
                        let says = if o.description.is_empty() {
                            &o.value
                        } else {
                            &o.description
                        };
                        (o.value.clone(), json!(says))
                    })
                    .collect();
                json!({ "type": "choice", "instructions": q.ask, "criteria": criteria })
            }
            QuestionKind::Score { levels } => {
                let criteria: Vec<String> = levels
                    .iter()
                    .map(|l| {
                        if l.description.is_empty() {
                            l.value.clone()
                        } else {
                            format!("{}: {}", l.value, l.description)
                        }
                    })
                    .collect();
                json!({ "type": "score", "instructions": q.ask, "criteria": criteria })
            }
        };
        questions.insert(q.name.clone(), asked);
    }
    Ok(json!({ "model": model, "state": req.context, "questions": questions }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider_error;

    /// The three questions the live answers below were given to.
    fn asked() -> DecisionRequest {
        DecisionRequest {
            model: String::new(),
            context: "cargo test failed: unresolved import".into(),
            images: Vec::new(),
            questions: vec![
                Question::yes_no("is_flake", "Is this failure a flaky test?"),
                Question::choice(
                    "next",
                    "What should happen next?",
                    vec![
                        DecisionOption::new("retry", "Run the same job again unchanged."),
                        DecisionOption::new("fix", "The change has a defect."),
                        DecisionOption::new("ask_owner", ""),
                    ],
                ),
                Question::score(
                    "severity",
                    "How severe is this failure?",
                    vec![
                        DecisionOption::new("cosmetic", "Nothing is blocked."),
                        DecisionOption::new("blocks the change", ""),
                        DecisionOption::new("blocks everyone", "Main is broken."),
                    ],
                ),
            ],
        }
    }

    #[test]
    fn the_decisions_dialect_asks_with_lists_and_reads_the_live_answer() {
        let req = asked();
        let body = Dialect::Decisions
            .request_body("v", "gpt-6-luna-decisions", &req)
            .unwrap();
        assert_eq!(
            body,
            json!({
                "model": "gpt-6-luna-decisions",
                "input": "cargo test failed: unresolved import",
                "questions": [
                    {"type": "predicate", "name": "is_flake", "instructions": "Is this failure a flaky test?"},
                    {"type": "choice", "name": "next", "instructions": "What should happen next?", "choices": [
                        {"value": "retry", "description": "Run the same job again unchanged."},
                        {"value": "fix", "description": "The change has a defect."},
                        {"value": "ask_owner"},
                    ]},
                    {"type": "score", "name": "severity", "instructions": "How severe is this failure?", "levels": [
                        {"label": "cosmetic", "description": "Nothing is blocked."},
                        {"label": "blocks the change"},
                        {"label": "blocks everyone", "description": "Main is broken."},
                    ]},
                ],
            })
        );
        // What Copilot answered on 2026-12-15, with the usage shortened.
        let reply = json!({"model":"gpt-6-luna","answers":[
            {"type":"predicate","name":"is_flake","probability":0.09},
            {"type":"choice","name":"next","choice":"fix","probabilities":[{"value":"retry","probability":0.01},{"value":"fix","probability":0.98},{"value":"ask_owner","probability":0.01}],"confidence":0.97},
            {"type":"score","name":"severity","score":0.99,"probabilities":[{"value":0,"label":"cosmetic","probability":0.02},{"value":1,"label":"blocks the change","probability":0.97},{"value":2,"label":"blocks everyone","probability":0.01}],"confidence":0.96}],
            "usage":{"input_tokens":445,"output_tokens":0,"total_tokens":445}});
        let d = Dialect::Decisions.decision("v", &req, &reply).unwrap();
        assert_eq!(d.model, "gpt-6-luna");
        assert_eq!(d.usage.prompt_tokens, 445);
        assert_eq!(d.usage.completion_tokens, 0);
        let words: Vec<&str> = d.answers.iter().map(Answer::word).collect();
        assert_eq!(words, ["no", "fix", "blocks the change"]);
        assert_eq!(d.answers[0].kind, AnswerKind::YesNo { probability: 0.09 });
        assert_eq!(d.answers[0].probability(), Some(0.91));
        assert_eq!(d.answer("next").unwrap().probability(), Some(0.98));
        let AnswerKind::Score {
            score,
            level,
            confidence,
            probabilities,
        } = &d.answer("severity").unwrap().kind
        else {
            panic!("severity is a score");
        };
        assert_eq!((*score, *confidence), (0.99, 0.96));
        assert_eq!(level, "blocks the change");
        assert_eq!(
            probabilities
                .iter()
                .map(|p| (p.value.as_str(), p.probability))
                .collect::<Vec<_>>(),
            [
                ("cosmetic", 0.02),
                ("blocks the change", 0.97),
                ("blocks everyone", 0.01)
            ]
        );
    }

    #[test]
    fn the_system_one_dialect_asks_with_maps_and_reads_the_live_answer() {
        let req = asked();
        let body = Dialect::SystemOne
            .request_body("v", "microsoft-decision-1-1", &req)
            .unwrap();
        assert_eq!(
            body,
            json!({
                "model": "microsoft-decision-1-1",
                "state": "cargo test failed: unresolved import",
                "questions": {
                    "is_flake": {"type": "noul", "instructions": "Is this failure a flaky test?"},
                    "next": {"type": "choice", "instructions": "What should happen next?", "criteria": {
                        "retry": "Run the same job again unchanged.",
                        "fix": "The change has a defect.",
                        "ask_owner": "ask_owner",
                    }},
                    "severity": {"type": "score", "instructions": "How severe is this failure?", "criteria": [
                        "cosmetic: Nothing is blocked.",
                        "blocks the change",
                        "blocks everyone: Main is broken.",
                    ]},
                },
            })
        );
        // What Copilot answered on 2026-12-15.
        let reply = json!({"model":"microsoft-decision-1.1","answers":{
            "is_flake":{"type":"noul","noul":0.006567113867391262},
            "next":{"type":"choice","choice":"fix","confidence":0.9820483312597366,"probabilities":{"ask_owner":0.01112788301176495,"fix":0.9880322208398243,"retry":0.0008398961484106288}},
            "severity":{"type":"score","score":1.1327740852655104,"confidence":0.634930101503606,"legend":{"0":"cosmetic","1":"blocks the change","2":"blocks everyone"},"probabilities":{"0":0.055302923532709394,"1":0.7566200676690706,"2":0.1880770087982199}}},
            "usage":{"input_tokens":145,"output_tokens":3}});
        let d = Dialect::SystemOne.decision("v", &req, &reply).unwrap();
        assert_eq!(d.model, "microsoft-decision-1.1");
        assert_eq!((d.usage.prompt_tokens, d.usage.completion_tokens), (145, 3));
        let words: Vec<&str> = d.answers.iter().map(Answer::word).collect();
        assert_eq!(words, ["no", "fix", "blocks the change"]);
        let AnswerKind::Choice { probabilities, .. } = &d.answers[1].kind else {
            panic!("next is a choice");
        };
        assert_eq!(
            probabilities
                .iter()
                .map(|p| p.value.as_str())
                .collect::<Vec<_>>(),
            ["retry", "fix", "ask_owner"],
            "in the order the options were given"
        );
        assert_eq!(d.answers[2].probability(), Some(0.7566200676690706));
    }

    #[test]
    fn pictures_ride_in_the_decisions_dialect_and_are_refused_in_system_one() {
        let req = DecisionRequest {
            context: "A picture.".into(),
            images: vec![ImageContent {
                media_type: "image/png".into(),
                data: "QUJD".into(),
            }],
            questions: vec![Question::yes_no("red", "Is the picture red?")],
            ..DecisionRequest::default()
        };
        let body = Dialect::Decisions.request_body("v", "m", &req).unwrap();
        assert_eq!(
            body["input"],
            json!([{"role": "user", "content": [
                {"type": "input_text", "text": "A picture."},
                {"type": "input_image", "image_url": "data:image/png;base64,QUJD"},
            ]}])
        );
        let err = Dialect::SystemOne.request_body("v", "m", &req).unwrap_err();
        assert_eq!(provider_error(&err).unwrap().code, "no_pictures");
    }

    #[test]
    fn a_refusal_a_missing_answer_and_a_wrong_kind_are_told_apart() {
        let req = DecisionRequest {
            questions: vec![
                Question::yes_no("a", "Is it?"),
                Question::yes_no("b", "Is it not?"),
            ],
            ..DecisionRequest::default()
        };
        let refused = json!({"answers": [
            {"type": "refusal", "name": "a"},
            {"type": "predicate", "name": "b", "probability": 0.5},
        ]});
        let d = Dialect::Decisions.decision("v", &req, &refused).unwrap();
        assert_eq!(d.answers[0].kind, AnswerKind::Refused);
        assert_eq!(d.answers[0].word(), "refused");
        assert_eq!(d.answers[0].probability(), None);
        assert_eq!(d.answers[1].word(), "yes", "an even answer reads as yes");

        let short = json!({"answers": [{"type": "predicate", "name": "a", "probability": 1.0}]});
        let err = Dialect::Decisions.decision("v", &req, &short).unwrap_err();
        assert!(err.to_string().contains("no answer for \"b\""), "{err}");

        let wrong =
            json!({"answers": {"a": {"type": "choice", "choice": "x"}, "b": {"noul": 0.1}}});
        let err = Dialect::SystemOne.decision("v", &req, &wrong).unwrap_err();
        assert!(err.to_string().contains("not the kind"), "{err}");
    }

    #[test]
    fn check_names_what_a_vendor_would_refuse_without_a_word() {
        let ok = asked();
        check("v", &ok).unwrap();
        let broken = |change: &dyn Fn(&mut DecisionRequest)| {
            let mut req = asked();
            change(&mut req);
            let err = check("v", &req).unwrap_err();
            let perr = provider_error(&err).unwrap().clone();
            assert_eq!(perr.code, "invalid_decision");
            assert!(!perr.retryable);
            perr.message
        };
        assert!(broken(&|r| r.questions.clear()).contains("at least one question"));
        assert!(broken(&|r| r.questions[0].name = "has space".into()).contains("must be 1 to 64"));
        assert!(broken(&|r| r.questions[0].name.clear()).contains("must be 1 to 64"));
        assert!(broken(&|r| r.questions[1].name = "is_flake".into()).contains("two questions"));
        assert!(broken(&|r| r.questions[0].ask = "  ".into()).contains("asks nothing"));
        assert!(
            broken(&|r| r.questions[1].kind = QuestionKind::Choice {
                options: vec![DecisionOption::new("only", "")],
            })
            .contains("at least two options")
        );
        assert!(
            broken(&|r| r.questions[2].kind = QuestionKind::Score {
                levels: vec![
                    DecisionOption::new("low", ""),
                    DecisionOption::new("low", "")
                ],
            })
            .contains("names \"low\" twice")
        );
        assert!(
            broken(&|r| r.questions[2].kind = QuestionKind::Score {
                levels: vec![DecisionOption::new("low", ""), DecisionOption::new(" ", "")],
            })
            .contains("without a value")
        );
    }

    #[test]
    fn questions_and_answers_read_and_write_as_tagged_json() {
        let questions: Vec<Question> = serde_json::from_value(json!([
            {"name": "a", "type": "yes_no", "ask": "Is it?"},
            {"name": "b", "type": "choice", "ask": "Which?", "options": [{"value": "x"}, {"value": "y", "description": "the other"}]},
            {"name": "c", "type": "score", "ask": "How much?", "levels": [{"value": "low"}, {"value": "high"}]},
        ]))
        .unwrap();
        assert_eq!(questions[0], Question::yes_no("a", "Is it?"));
        assert_eq!(
            questions[1],
            Question::choice(
                "b",
                "Which?",
                vec![
                    DecisionOption::new("x", ""),
                    DecisionOption::new("y", "the other")
                ]
            )
        );
        let answer = Answer {
            name: "a".into(),
            kind: AnswerKind::YesNo { probability: 0.25 },
        };
        assert_eq!(
            serde_json::to_value(&answer).unwrap(),
            json!({"name": "a", "type": "yes_no", "probability": 0.25})
        );
        assert_eq!(
            Dialect::of_endpoints(&["/v1/systemone".to_string()]),
            Some(Dialect::SystemOne)
        );
        assert_eq!(Dialect::of_endpoints(&["/responses".to_string()]), None);
    }
}
