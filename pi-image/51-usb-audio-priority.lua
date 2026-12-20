-- Prioritize any USB audio output over HDMI / built-in audio on WirePlumber 0.4 (Raspberry Pi OS Bookworm).
table.insert(alsa_monitor.rules, {
  matches = {
    {
      { "node.name", "matches", "alsa_output.usb-*" },
    },
  },
  apply_properties = {
    ["priority.driver"] = 2000,
    ["priority.session"] = 2000,
  },
})
