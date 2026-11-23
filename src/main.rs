use std::env;
use std::process::ExitCode;

use cc16::cli;
use cc16::driver;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let opts = match cli::parse_args(&args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("cc16: error: {}", e);
            return ExitCode::FAILURE;
        }
    };

    if opts.show_help {
        print!("{}", cli::help_text());
        return ExitCode::SUCCESS;
    }
    if opts.show_version {
        println!("{}", cli::version_text());
        return ExitCode::SUCCESS;
    }

    if let Err(e) = driver::run_driver(&opts) {
        eprintln!("{}", e);
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}
