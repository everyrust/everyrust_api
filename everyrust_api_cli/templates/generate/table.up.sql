CREATE TABLE {{ table }} (
    id uuid PRIMARY KEY,
{%- for f in fields %}
    {{ f.sql }},
{%- endfor %}
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
{%- for f in fields if f.references %}
CREATE INDEX {{ table }}_{{ f.column }} ON {{ table }} ({{ f.column }});
{%- endfor %}
