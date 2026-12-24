mod common;

use common::{MIGRATOR, Post, User};
use everyrust_api::{prelude::*, sqlx};

async fn user(db: &Db, name: &str) -> User {
    User::create(db, User::NAME.set(name)).await.unwrap()
}

async fn post(db: &Db, user: &User, title: &str, likes: i32) -> Post {
    let changes = (
        Post::USER_ID.set(user.id),
        Post::TITLE.set(title),
        Post::LIKES.set(likes),
    );
    Post::create(db, changes).await.unwrap()
}

fn titles(posts: &[Post]) -> Vec<&str> {
    posts.iter().map(|p| p.title.as_str()).collect()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn creates_changes_and_removes(db: Db) {
    let ann = user(&db, "Ann").await;
    let first = post(&db, &ann, "Hi", 1).await;
    assert_eq!(first.subtitle, None);

    let second = first
        .update(
            &db,
            (Post::SUBTITLE.set("There".to_owned()), Post::ORDER.set(7)),
        )
        .await
        .unwrap();
    assert_eq!(second.subtitle.as_deref(), Some("There"));
    assert_eq!((second.order, &second.title), (7, &first.title));
    assert!(second.updated_at > first.updated_at);

    let third = second.update(&db, Post::SUBTITLE.set(None)).await.unwrap();
    assert_eq!(third.subtitle, None);
    let same = third.update(&db, Vec::new()).await.unwrap();
    assert_eq!(same.title, third.title);

    same.clone().delete(&db).await.unwrap();
    assert!(matches!(
        same.clone().delete(&db).await,
        Err(Error::NotFound)
    ));
    assert!(matches!(
        Post::find(&db, same.id).await,
        Err(Error::NotFound)
    ));
    assert!(matches!(
        same.update(&db, Post::LIKES.set(1)).await,
        Err(Error::NotFound)
    ));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn finds_what_matches(db: Db) {
    let ann = user(&db, "Ann").await;
    for (title, likes) in [("100% tea", 5), ("Tea_time", 3), ("Coffee", 9), ("tea", 1)] {
        post(&db, &ann, title, likes).await;
    }
    let find = async |filter| {
        let posts = Post::query().filter(filter).all(&db).await.unwrap();
        titles(&posts).join(", ")
    };
    assert_eq!(find(Post::LIKES.gt(3)).await, "100% tea, Coffee");
    assert_eq!(find(Post::LIKES.lte(3)).await, "Tea_time, tea");
    assert_eq!(find(Post::TITLE.starts_with("TEA")).await, "Tea_time, tea");
    // These have a meaning in SQL, but not here.
    assert_eq!(find(Post::TITLE.contains("%")).await, "100% tea");
    assert_eq!(find(Post::TITLE.contains("_")).await, "Tea_time");
    assert_eq!(find(Post::TITLE.eq("' OR 1=1 --")).await, "");
    assert_eq!(
        find(Post::TITLE.is_in(["tea", "Coffee"])).await,
        "Coffee, tea"
    );
    assert_eq!(find(Post::TITLE.is_in(Vec::<String>::new())).await, "");
    assert_eq!(find(!Post::TITLE.contains("tea")).await, "Coffee");
    assert_eq!(find(Post::SUBTITLE.is_not_null()).await, "");

    // `or` stays inside its own filter.
    let posts = Post::query()
        .filter(Post::LIKES.eq(1).or(Post::LIKES.eq(9)))
        .filter(Post::TITLE.eq("tea"))
        .all(&db)
        .await
        .unwrap();
    assert_eq!(titles(&posts), ["tea"]);

    let posts = Post::query()
        .order_by(Post::LIKES.desc())
        .limit(2)
        .offset(1)
        .all(&db)
        .await
        .unwrap();
    assert_eq!(titles(&posts), ["100% tea", "Tea_time"]);

    let all = Post::query();
    assert_eq!(all.count(&db).await.unwrap(), 4);
    let none = Post::query().filter(Post::LIKES.gt(100));
    assert!(!none.exists(&db).await.unwrap());
    assert!(none.first(&db).await.unwrap().is_none());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn pages_have_every_row_once(db: Db) {
    let ann = user(&db, "Ann").await;
    for i in 0..5 {
        post(&db, &ann, &i.to_string(), 0).await;
    }
    let mut all = Vec::new();
    for number in 1..=3 {
        let query = Post::query().order_by(Post::LIKES.asc());
        let page = query.page(&db, Page::new(number, 2)).await.unwrap();
        assert_eq!(page.total, 5);
        all.extend(page.data);
    }
    assert_eq!(titles(&all), ["0", "1", "2", "3", "4"]);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn follows_relations(db: Db) {
    let ann = user(&db, "Ann").await;
    let bob = user(&db, "Bob").await;
    let of_ann = post(&db, &ann, "A", 0).await;
    let of_bob = post(&db, &bob, "B", 0).await;
    let of_bob = of_bob
        .update(&db, Post::EDITOR_ID.set(ann.id))
        .await
        .unwrap();

    assert_eq!(of_ann.user(&db).await.unwrap(), ann);
    assert_eq!(of_ann.editor(&db).await.unwrap(), None);
    assert_eq!(of_bob.editor(&db).await.unwrap(), Some(ann.clone()));
    assert_eq!(titles(&ann.posts().all(&db).await.unwrap()), ["A"]);
    assert_eq!(titles(&ann.edited().all(&db).await.unwrap()), ["B"]);
    // Someone else's row is not found.
    assert!(matches!(
        ann.posts().find(&db, of_bob.id).await,
        Err(Error::NotFound)
    ));

    let users = User::find_many(&db, [of_ann.user_id, of_bob.user_id])
        .await
        .unwrap();
    assert_eq!(users[&of_bob.user_id].name, "Bob");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn changes_many_rows(db: Db) {
    let ann = user(&db, "Ann").await;
    for likes in 1..=4 {
        post(&db, &ann, "x", likes).await;
    }
    let few = || Post::query().filter(Post::LIKES.lt(3));
    let changed = few().update_all(&db, Post::TITLE.set("few")).await.unwrap();
    assert_eq!(changed, 2);
    assert_eq!(few().delete_all(&db).await.unwrap(), 2);
    assert_eq!(Post::query().count(&db).await.unwrap(), 2);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_transaction_does_all_or_nothing(db: Db) {
    let count = async || User::query().count(&db).await.unwrap();
    let failed = transaction!(db, async |tx| {
        User::create(&mut *tx, User::NAME.set("Ann")).await?;
        assert_eq!(User::query().count(&mut *tx).await?, 1);
        assert_eq!(count().await, 0, "others don't see it yet");
        User::create(&mut *tx, User::NAME.set("Ann")).await
    });
    assert!(matches!(failed, Err(Error::Conflict(_))));
    assert_eq!(count().await, 0);

    let ann = transaction!(db, async |tx| {
        User::create(&mut *tx, User::NAME.set("Ann")).await
    })
    .unwrap();
    assert_eq!(User::find(&db, ann.id).await.unwrap(), ann);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_transaction_in_conflict_runs_again(db: Db) {
    let ann = user(&db, "Ann").await;
    let id = post(&db, &ann, "x", 0).await.id;
    let mut runs = 0;
    let after = transaction!(db, async |tx| {
        runs += 1;
        let post = Post::find(&mut *tx, id).await?;
        if runs == 1 {
            // Someone else is faster.
            post.update(&db, Post::LIKES.set(10)).await?;
        }
        post.update(&mut *tx, Post::LIKES.set(post.likes + 1)).await
    })
    .unwrap();
    assert_eq!((runs, after.likes), (2, 11));

    // It gives up at some point, and the client can try again.
    let never = transaction!(db, async |tx| {
        let post = Post::find(&mut *tx, id).await?;
        post.update(&db, Post::LIKES.set(0)).await?;
        post.update(&mut *tx, Post::LIKES.set(1)).await
    });
    assert_eq!(never.unwrap_err().status(), 503);
    assert_eq!(Post::find(&db, id).await.unwrap().likes, 0);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn errors_of_the_database_say_what_is_wrong(db: Db) {
    let ann = user(&db, "Ann").await;
    let again = User::create(&db, User::NAME.set("Ann")).await;
    assert!(matches!(again, Err(Error::Conflict(_))));
    post(&db, &ann, "x", 0).await;
    assert!(matches!(ann.delete(&db).await, Err(Error::Conflict(_))));
}
