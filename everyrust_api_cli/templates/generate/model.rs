use everyrust_api::prelude::*;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use validator::Validate;

#[derive(Debug, Clone, Serialize, ToSchema, Model)]
pub struct {{ model }} {
    pub id: Uuid,
{%- for f in fields %}
{%- if f.references %}
    #[belongs_to(super::{{ f.references }})]
{%- endif %}
    pub {{ f.column }}: {{ f.rust }},
{%- endfor %}
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// What a client can send to create or to change a {{ words }}.
#[derive(Debug, Clone, Deserialize, Validate, ToSchema, Changes)]
#[changes({{ model }})]
pub struct {{ model }}Input {
{%- for f in inputs %}
{%- if f.validate %}
    #[validate({{ f.validate }})]
{%- endif %}
    pub {{ f.column }}: {{ f.rust }},
{%- endfor %}
}
