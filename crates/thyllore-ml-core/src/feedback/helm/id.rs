use serde::{Deserialize, Serialize};
use uuid::Uuid;

macro_rules! random_id {
    ($name:ident) => {
        #[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            pub fn generate() -> Self {
                Self(Uuid::new_v4().to_string())
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }
    };
}

random_id!(TurnId);
random_id!(SessionId);
random_id!(SubmitterId);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_ids_differ() {
        assert_ne!(TurnId::generate(), TurnId::generate());
    }

    #[test]
    fn an_id_serializes_as_a_bare_string() {
        let id = SessionId::generate();
        let json = serde_json::to_value(&id).expect("serialize");
        assert_eq!(json, serde_json::Value::String(id.as_str().to_string()));
    }
}
