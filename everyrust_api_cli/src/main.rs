//! The command `everyrust-api`.

mod field;
mod generate;
mod new;
mod project;

use std::{path::PathBuf, process::ExitCode};

use anyhow::Result;
use clap::{Parser, Subcommand};

use project::Project;

/// Creates APIs in Rust, and adds to them.
#[derive(Parser)]
#[command(name = "everyrust-api", version, after_help = APP_COMMANDS)]
struct Arguments {
    #[command(subcommand)]
    command: Command,
}

const APP_COMMANDS: &str = "\
Commands of your app, which this runs with cargo:
  server, s     Start the server
  db            create, migrate, rollback, status, seed, setup, reset, drop
  routes        List the paths
  console, c    Look at the data, and change it
  openapi       Print the description of the API";

#[derive(Subcommand)]
enum Command {
    /// Create an app
    New {
        /// A new folder. Its name is the name of the app, such as my-api
        folder: PathBuf,
        /// Use Everyrust API from this folder, and not from GitHub
        #[arg(long)]
        path: Option<PathBuf>,
    },
    /// Add code to the app in this folder
    #[command(alias = "g", subcommand)]
    Generate(Generate),
    #[command(external_subcommand)]
    App(Vec<String>),
}

const FIELDS: &str = "\
Fields are name:type. A ? after the type means that it can be empty, and :unique that no
two rows have the same.

  string, text, email, url, int, bigint, float, bool, date, datetime, uuid, json
  references    belongs to another model, such as user:references

With user:references, everyone has their own rows and can't see those of others.

Example:
  everyrust-api generate scaffold Post title:string body:text? slug:string:unique user:references";

#[derive(Subcommand)]
enum Generate {
    /// A model with its table, paths and tests
    #[command(after_help = FIELDS)]
    Scaffold {
        /// Such as Post
        model: String,
        fields: Vec<String>,
        /// Let everyone use it without a token
        #[arg(long)]
        public: bool,
    },
    /// A model with its table
    #[command(after_help = FIELDS)]
    Model { model: String, fields: Vec<String> },
    /// A change to the database. `add_x_to_posts` and `remove_x_from_posts` fill it
    #[command(after_help = FIELDS)]
    Migration { name: String, fields: Vec<String> },
    /// A controller with one path
    Controller { name: String },
    /// A mail as text and HTML
    Mailer { name: String },
}

fn main() -> ExitCode {
    match run(Arguments::parse().command) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(command: Command) -> Result<ExitCode> {
    match command {
        Command::New { folder, path } => new::create(&folder, path.as_deref())?,
        Command::Generate(command) => {
            let project = Project::find()?;
            match command {
                Generate::Scaffold {
                    model,
                    fields,
                    public,
                } => {
                    generate::scaffold(&project, &model, &fields, public)?;
                }
                Generate::Model { model, fields } => {
                    generate::model(&project, &model, &fields)?;
                }
                Generate::Migration { name, fields } => {
                    generate::migration(&project, &name, &fields)?;
                }
                Generate::Controller { name } => generate::controller(&project, &name)?,
                Generate::Mailer { name } => generate::mailer(&project, &name)?,
            }
        }
        Command::App(arguments) => return Project::find()?.run(&arguments),
    }
    Ok(ExitCode::SUCCESS)
}
