# Themes

A theme is a small JSON file that overrides CSS custom properties.
Copy one into Ferah's themes folder (**Settings → Custom themes → Open folder**) and pick it in the theme menu.

```json
{
  "name": "Sunset",
  "dark": true,
  "vars": { "--accent": "#ff7a59", "--accent-2": "#ffb347" }
}
```

Available variables: `--bg`, `--bg-solid`, `--surface`, `--surface-2`, `--border`, `--highlight`,
`--text`, `--muted`, `--faint`, `--track`, `--accent`, `--accent-2`, `--accent-3`,
`--good`, `--warn`, `--bad`, `--glow-1`, `--glow-2`.

For safety, values may only contain colors, numbers and simple functions such as `rgba()`.
Anything with `url(`, `var(`, `image` or CSS syntax characters is rejected, so a theme can never
load remote content or inject styles. Share your theme with a pull request to this folder.
