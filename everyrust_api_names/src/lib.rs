//! Names by convention: the model `BlogPost` has the table `blog_posts`, and others refer
//! to it with `blog_post_id`.

use heck::{ToSnakeCase, ToUpperCamelCase};

const IRREGULAR: &[(&str, &str)] = &[
    ("person", "people"),
    ("child", "children"),
    ("man", "men"),
    ("woman", "women"),
    ("foot", "feet"),
    ("tooth", "teeth"),
    ("mouse", "mice"),
    ("quiz", "quizzes"),
    ("leaf", "leaves"),
    ("life", "lives"),
    ("shelf", "shelves"),
    ("hero", "heroes"),
    ("potato", "potatoes"),
    ("tomato", "tomatoes"),
    ("analysis", "analyses"),
    ("movie", "movies"),
    ("cookie", "cookies"),
    ("status", "statuses"),
    ("bus", "buses"),
];

const SAME: &[&str] = &[
    "equipment",
    "information",
    "news",
    "series",
    "species",
    "metadata",
    "money",
    "feedback",
    "sheep",
    "fish",
];

/// `blog_post` becomes `blog_posts`. Only the last word changes.
pub fn plural(name: &str) -> String {
    let (start, word) = split(name);
    let word = if SAME.contains(&word) || IRREGULAR.iter().any(|(_, many)| *many == word) {
        word.to_owned()
    } else if let Some((_, many)) = IRREGULAR.iter().find(|(one, _)| *one == word) {
        (*many).to_owned()
    } else if let Some(stem) = word.strip_suffix('y').filter(|s| !s.ends_with(vowel)) {
        format!("{stem}ies")
    } else if ["s", "x", "z", "ch", "sh"]
        .iter()
        .any(|end| word.ends_with(end))
    {
        format!("{word}es")
    } else {
        format!("{word}s")
    };
    format!("{start}{word}")
}

/// `blog_posts` becomes `blog_post`. A name that is singular stays.
pub fn singular(name: &str) -> String {
    let (start, word) = split(name);
    let word = if SAME.contains(&word) || IRREGULAR.iter().any(|(one, _)| *one == word) {
        word.to_owned()
    } else if let Some((one, _)) = IRREGULAR.iter().find(|(_, many)| *many == word) {
        (*one).to_owned()
    } else if let Some(stem) = word.strip_suffix("ies") {
        format!("{stem}y")
    } else if let Some(stem) = word.strip_suffix("es").filter(|s| {
        ["ss", "x", "z", "ch", "sh"]
            .iter()
            .any(|end| s.ends_with(end))
    }) {
        stem.to_owned()
    } else if word.ends_with("ss") || word.ends_with("us") || word.ends_with("is") {
        word.to_owned()
    } else {
        word.strip_suffix('s').unwrap_or(word).to_owned()
    };
    format!("{start}{word}")
}

/// `BlogPost`, `blog-post` and `blog_posts` are all the model `BlogPost`.
pub fn model(name: &str) -> String {
    singular(&name.to_snake_case()).to_upper_camel_case()
}

/// The table of a model.
pub fn table(model: &str) -> String {
    plural(&model.to_snake_case())
}

/// `BlogPost` becomes `blog_post`.
pub fn snake(name: &str) -> String {
    name.to_snake_case()
}

fn split(name: &str) -> (&str, &str) {
    name.rfind('_').map_or(("", name), |i| name.split_at(i + 1))
}

fn vowel(letter: char) -> bool {
    "aeiou".contains(letter)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_go_both_ways() {
        for (one, many) in [
            ("post", "posts"),
            ("blog_post", "blog_posts"),
            ("category", "categories"),
            ("day", "days"),
            ("box", "boxes"),
            ("address", "addresses"),
            ("branch", "branches"),
            ("person", "people"),
            ("sales_person", "sales_people"),
            ("status", "statuses"),
            ("house", "houses"),
            ("news", "news"),
        ] {
            assert_eq!(plural(one), many);
            assert_eq!(singular(many), one);
            assert_eq!(singular(one), one);
        }
    }

    #[test]
    fn a_model_has_one_name_however_it_is_written() {
        for name in ["BlogPost", "blog-post", "blog_posts", "BlogPosts"] {
            assert_eq!(model(name), "BlogPost");
        }
        assert_eq!(table("BlogPost"), "blog_posts");
    }
}
