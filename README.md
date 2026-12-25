# Straightwire

A virtual audio device for macOS, written in Rust. Whatever one app plays into it, other apps hear as a microphone, with every sample unchanged. Use it to send a processed mic from OBS to Zoom, Teams, Discord or a browser.

It does the same job as [BlackHole](https://github.com/ExistentialAudio/BlackHole), with one difference that matters when the audio starts at a real microphone: **Straightwire runs on your interface's clock.**

## Why the clock matters

A virtual device has no hardware, so it normally counts time with the Mac's own clock. Your audio interface has its own crystal, and the two never agree. A MOTU M2 measured against its Mac ran 38 parts per million slow, which is about 1.8 samples every second.

An app that reads the interface and plays into the virtual device is handed slightly fewer samples than the device asks for. Its buffer drains, runs dry, and you hear a hole. Then it fills up and starts draining again.

Straightwire's agent compares the two clocks every two seconds and sets the virtual device to the interface's real speed, correcting any offset that has built up. It reads the interface's clock without opening its microphone, so it never shows up as an app using the mic. Nothing is resampled. The device simply asks for samples at the rate they really arrive.

## What else is different

- **No volume and no mute.** BlackHole has both, and an app or a keyboard key can leave the device quiet or silent. Straightwire has nothing to change.
- **No locks on the audio thread.** The ring buffer and the clock are both read without waiting for another thread.
- **Missing audio costs only what is missing.** If a block arrives incomplete, the frames that did arrive are played.
- **It can stay your default input.** With `--default-input`, the agent puts Straightwire back whenever another device takes over.

What is not different: at rest BlackHole is bit exact too, and copying audio costs both about the same, under 0.2 µs per 512 frames.

## Install

You need Rust and the Xcode command line tools.

```sh
scripts/build.sh
build/straightwire devices
scripts/install.sh --follow "<UID of your interface>" --default-input
```

`--follow` names the device whose clock to match. Leave it out to use the current default input. Installing asks for an administrator password and restarts coreaudiod, so sound cuts out for a moment.

In OBS, choose Straightwire under Settings, Audio, Advanced, Monitoring Device. Then set your mic to Monitor and Output in Advanced Audio Properties.

macOS has no way to hide a microphone from other apps. An app that was told to use one by name keeps using it until you change that app's own setting.

`scripts/uninstall.sh` removes everything.

## Checking it

```sh
straightwire status
```

This shows the rate the device is running at and counts any audio that was late or missing.

```sh
cargo test
scripts/loopback.sh Straightwire_UID 60 512
```

The loopback test plays a counter into the device from one process and records it from another, through coreaudiod, and counts every frame that is silent, altered or out of order. It works on any stereo virtual device, so you can run it on BlackHole as well.

```sh
cargo build --release --lib --example compare
target/release/examples/compare target/release/libstraightwire.dylib Straightwire_Create
```

This loads a compiled driver directly and measures how it handles late audio and what each block costs.

## Limits

Stereo, 32-bit float, at 44.1, 48, 88.2 or 96 kHz. One device.

## Licence

GPL-3.0-only. Straightwire is new code, but BlackHole's source showed how a driver of this kind is put together, and it is under the same licence. Straightwire is not affiliated with or endorsed by Existential Audio.
