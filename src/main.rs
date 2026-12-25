mod agent;
#[cfg(test)]
mod fake;
mod follow;
mod hal;

use std::error::Error;
use std::process::ExitCode;

use straightwire::driver::DEVICE_UID;
use straightwire::ffi::selector;

const USAGE: &str = "\
straightwire status                               show the device, its clock and its counters
straightwire devices                              list input devices and their UIDs
straightwire agent --follow <uid> [--default-input]
                                                  keep in step with a device, and optionally
                                                  keep Straightwire the default input";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        ["status"] => status(),
        ["devices"] => devices(),
        ["agent", "--follow", uid] => agent::run(agent::Options { follow: uid.to_string(), default_input: false }),
        ["agent", "--follow", uid, "--default-input"] => {
            agent::run(agent::Options { follow: uid.to_string(), default_input: true })
        }
        _ => Err(USAGE.into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn devices() -> Result<(), Box<dyn Error>> {
    let default = hal::default_input()?;
    for device in hal::devices()?.into_iter().filter(|device| hal::has_input(*device)) {
        let mark = if device == default { "*" } else { " " };
        println!("{mark} {}\t{}", hal::text(device, selector::UID)?, hal::text(device, selector::NAME)?);
    }
    Ok(())
}

fn status() -> Result<(), Box<dyn Error>> {
    let device = hal::find(DEVICE_UID)?.ok_or("Straightwire is not installed, or coreaudiod did not load it")?;
    let nominal = hal::nominal_rate(device)?;
    let running = hal::number(device, selector::IS_RUNNING_SOMEWHERE)? != 0;
    let stats = hal::text(device, selector::STRAIGHTWIRE_STATS)?;
    let stats: Vec<&str> = stats.split(' ').collect();
    let [written, read, short, gaps, late] = stats[..] else { return Err("unreadable counters".into()) };

    println!("in use         {}", if running { "yes" } else { "no" });
    println!("default input  {}", if hal::default_input()? == device { "yes" } else { "no" });
    print!("rate           {nominal} Hz");
    if running {
        let timeline = hal::text(device, selector::STRAIGHTWIRE_CLOCK)?;
        let ticks: f64 = timeline.rsplit(' ').next().unwrap_or_default().parse()?;
        let actual = straightwire::ffi::host_ticks_per_second() / ticks;
        print!(", running at {actual:.3} Hz ({:+.1} ppm)", (actual / nominal - 1.0) * 1e6);
    }
    println!("\nwritten        {written} frames");
    println!("read           {read} frames");
    println!("short reads    {short}");
    println!("write gaps     {gaps}");
    println!("late writes    {late}");
    Ok(())
}
