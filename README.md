# HomeNet Watch

**Like a baby monitor, but for your network.**

HomeNet Watch keeps an eye on everything connected to your home network so you don't have to. It finds every device, draws you a map, and pings you when your smart TV wanders off or a mystery gadget joins the party. It also shows which programs on your computer reach out to the internet, where they're connecting, and who made them. If something you trusted suddenly changes, you'll know.

Got a Synology, QNAP, or UGREEN NAS? It'll watch your disks, temps, and storage too.

Everything stays on your computer. No accounts, no cloud, no nonsense. Just your network, explained in plain English.

![Insights: what stands out, in plain words](docs/screenshots/insights.png)

## What it does

- **Your home network:** finds every device, checks that it's online and how fast it answers, and alerts you when something drops off or slows down. New devices wait in a New devices list where you can Add, Hide or Ignore them, and you can choose which alerts each device sends.
- **Network map:** draw rooms and drag devices into them, add labels, put your floor plan behind the map, and save it as a picture.
- **Know what's running:** Identify services finds what each device is running (web pages, SSH, file sharing, media servers) and recognizes common home products like Synology, Plex, UniFi and Home Assistant.
- **Your computer's internet use:** live and past upload/download, which programs connect where, which web addresses each program looked up, countries on a world map, and who signed each program.
- **Security alerts:** plain-English explanations with MITRE ATT&CK details, including spotting data hidden in web address lookups (DNS tunnelling) and programs reaching known-bad or phishing sites, using lookup lists that refresh themselves weekly.
- **Wi-Fi watch:** see your access points and the networks nearby, and get warned about fake copies of your Wi-Fi (evil twins).
- **Learns what's normal:** knows when each device is usually around and flags activity at odd hours, like a tablet online at 3 a.m.
- **Your own alert rules:** pick a device, a condition and a time window, for example "tell me if the NAS is down for 5 minutes".
- **Your NAS:** storage space, disk health, temperatures, processor, and traffic over SNMP.
- **Always on watch:** keeps running by the clock when the window is closed, can start with your computer, and can send alerts to your phone.
- **What's open to the internet:** a Port forwards page shows which ports your router has opened to the internet, where each one goes and what answers there, with an alert when a new one appears. The router's own services are listed separately.
- **Check it from your phone:** a password-protected web page lets you see the dashboard, devices and alerts from any phone or computer on your home network.
- **Always-on Raspberry Pi version:** run HomeNet Watch around the clock on a Raspberry Pi 4 or 5, set up with one line.
- **Home Assistant:** devices show up there by themselves through MQTT, ready for your automations.
- **Extras:** plain-language insights, a speed test, weekly reports, a one-click Settings Checkup, backup and restore, and update pop-ups when a new version is ready.

| | |
|---|---|
| ![Countries on a world map](docs/screenshots/countries.png) | ![Traffic now and over time](docs/screenshots/traffic.png) |
| ![NAS performance](docs/screenshots/performance.png) | |

## Download

Grab the file for your computer from the [Releases](../../releases) page.

| Your computer | File | How to start it |
|---|---|---|
| Windows 10 / 11 | `homenet-watch-windows-x86_64.exe` | Put it in a folder of your own (for example `Documents\HomeNet Watch`) and double-click it. |
| Mac (Intel or Apple silicon) | `homenet-watch-macos-universal` | In Terminal: `chmod +x homenet-watch-macos-universal`, then double-click it. The first time, see the security note below. |
| Linux (64-bit PC) | `homenet-watch-linux-x86_64` | `chmod +x homenet-watch-linux-x86_64`, then run it. Needs `ping` and `curl`. |
| Raspberry Pi (64-bit Raspberry Pi OS) | `homenet-watch-pi-setup.sh` | Run the one line below on the Pi. |

### Raspberry Pi (always on)

A computer that sleeps can't watch your network at night. A Raspberry Pi 4 or 5 running 64-bit Raspberry Pi OS (Lite is fine) can. Connect it to your router, open a terminal on the Pi (or ssh in), and run:

```
curl -fsSL https://github.com/superdale007/HomeNet-Watch/releases/latest/download/homenet-watch-pi-setup.sh | sudo bash
```

Pick a password for the web page when asked. When it finishes, it shows the address to open, like `http://raspberrypi.local:8080`. The setup checks the download's fingerprint, runs HomeNet Watch as its own limited user, and starts it whenever the Pi starts. Run the same line again to update or repair it.

**Seeing "Windows protected your PC" or a Mac security message?** HomeNet Watch isn't code-signed yet. On Windows, click **More info** then **Run anyway**. On a Mac, try to open it once, then go to **System Settings > Privacy & Security**, scroll down and click **Open Anyway**. (On macOS 14 Sonoma or older, you can also right-click the file and choose **Open**.) You only need to do this once.

**Tip:** keep it out of Program Files. In a folder of your own, it can update itself with one click.

## Privacy

Everything HomeNet Watch records stays on your computer. It only contacts the internet for:

- Your outside address (api.ipify.org, every 30 minutes)
- Speed tests, only when you press Start (speed.cloudflare.com)
- Country lookup for the world map, only if you turn it on (ip-api.com). Only internet addresses are sent, never your home devices or any content.
- Checks you set up yourself (web pages, DNS)
- Update checks (api.github.com), which you can turn off
- Phone alerts, only if you turn them on: the alert text goes through ntfy.sh, or your own ntfy server
- Lookup lists, weekly (can be turned off): downloads from feodotracker.abuse.ch, malware-filter.gitlab.io and wireshark.org. These only fetch the lists; nothing about you is sent.

Web address lookups are read from the list Windows already keeps on your computer. HomeNet Watch never sends extra lookups, and nothing is uploaded.

## License

GPL-3.0. See [LICENSE](LICENSE).

## Support

HomeNet Watch is made by **DDID: [DaleDumbsITDown.com](https://daledumbsitdown.com)**. If it helps you out, you can buy me an Energy Drink on [Ko-fi](https://ko-fi.com/superdale) or via PayPal (@dalemeredith).
