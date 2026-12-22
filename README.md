# HR-OSC

Sends your heart rate to VRChat avatar parameters over OSC.

[Docs](https://kamyu1537.github.io/hr-osc/)

## Avatar max heart rate

For local VRChat targets, hr-osc polls VRChat OSCQuery for a positive `Int` at `/avatar/parameters/hr_max`. Change the parameter name in **Settings → Params → Avatar max parameter**. Home shows the active maximum and its source.

At 90 BPM, an avatar maximum of 150 gives `hr_percent = 0.6`. If the parameter is missing, invalid, or times out, hr-osc falls back to the saved maximum (200 by default, giving 0.45). It retries automatically and never overwrites your setting. Remote OSC destinations use the saved maximum.

hr-osc sends only `hr_percent` and `hr_connected`. It never writes to `hr_max`. Discovery uses mDNS and does not bind UDP port 9001.

## License

hr-osc is free for personal use on your own computers, including copies for backup. See [LICENSE](LICENSE) for the full terms. You cannot redistribute, resell, or transfer hr-osc, copy or modify the code to sell it, or sell or distribute modified or bundled versions. The same terms apply whether you got hr-osc for free or paid through a support option.
