use color_eyre::eyre::{ContextCompat, bail};
use evdev::{Device, EventType, InputEvent, KeyCode, uinput::VirtualDevice};
use std::{
    fs,
    time::{Duration, Instant},
};

const DEBOUNCE: Duration = Duration::from_millis(28);

fn find_keyboard() -> color_eyre::Result<Device> {
    for entry in fs::read_dir("/dev/input")? {
        let path = entry?.path();

        if !path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("event")
        {
            continue;
        }

        let Ok(dev) = Device::open(&path) else {
            continue;
        };

        let input_id = dev.input_id();
        if input_id.vendor() == 0x046d
            && input_id.product() == 0xc541
            && dev
                .supported_keys()
                .is_some_and(|k| k.contains(KeyCode::KEY_A) && k.contains(KeyCode::KEY_I))
        {
            return Ok(dev);
        }
    }

    bail!("keyboard not found")
}

fn is_chatter(now: Instant, last_down: Option<Instant>, last_up: Option<Instant>) -> bool {
    last_up.is_some_and(|t| now.duration_since(t) < DEBOUNCE)
        || last_down.is_some_and(|t| now.duration_since(t) < DEBOUNCE)
}

fn main() -> color_eyre::Result<()> {
    let mut keyboard = find_keyboard()?;

    let keys = keyboard
        .supported_keys()
        .wrap_err("keyboard has no key capabilities")?;

    let mut virtual_kbd = VirtualDevice::builder()?
        .name("G915 Stutter Fix")
        .input_id(keyboard.input_id())
        .with_keys(keys)?
        // .with_msc(&msc)?
        .build()?;

    keyboard.grab()?;
    eprintln!("started!",);

    // Slot 0 = A, slot 1 = I.
    let mut last_down: [Option<Instant>; 2] = [None, None];
    let mut last_up: [Option<Instant>; 2] = [None, None];
    let mut suppress_up = [false; 2];
    let mut dropped = [0u32; 2];
    let mut batch: Vec<InputEvent> = Vec::new();

    loop {
        for ev in keyboard.fetch_events()? {
            match ev.event_type() {
                EventType::SYNCHRONIZATION => {
                    // emit() appends its own SYN_REPORT, so don't forward ours.
                    if !batch.is_empty() {
                        virtual_kbd.emit(&batch)?;
                        batch.clear();
                    }
                }
                EventType::KEY => {
                    let slot = match ev.code() {
                        c if c == KeyCode::KEY_A.0 => Some(0),
                        c if c == KeyCode::KEY_I.0 => Some(1),
                        _ => None,
                    };
                    let now = Instant::now();
                    match (slot, ev.value()) {
                        (Some(i), 1) => {
                            if is_chatter(now, last_down[i], last_up[i]) {
                                suppress_up[i] = true;
                                dropped[i] += 1;
                                last_down[i] = Some(now);
                                eprintln!(
                                    "dropped {} re-press (#{})",
                                    if i == 0 { "A" } else { "I" },
                                    dropped[i]
                                );
                                continue;
                            }
                            last_down[i] = Some(now);
                        }
                        (Some(i), 0) => {
                            if suppress_up[i] {
                                // A suppressed press must have a short hold; if the
                                // key was held longer, let the release through.
                                let short = last_down[i].is_some_and(|t| {
                                    now.duration_since(t) < Duration::from_millis(200)
                                });
                                suppress_up[i] = false;
                                if short {
                                    last_up[i] = Some(now);
                                    continue;
                                }
                            }
                            last_up[i] = Some(now);
                        }
                        // Auto-repeat always passes through unchanged.
                        _ => {}
                    }
                    batch.push(ev);
                }
                _ => batch.push(ev), // MSC_SCAN and friends pass through
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drops_measured_chatter_but_not_real_taps() {
        let now = Instant::now();
        assert!(is_chatter(now, None, Some(now - Duration::from_millis(22))));
        assert!(is_chatter(now, Some(now - Duration::from_millis(10)), None));
        assert!(!is_chatter(
            now,
            None,
            Some(now - Duration::from_millis(100))
        ));
        assert!(!is_chatter(now, None, None));
    }
}
