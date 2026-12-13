// Tailwind's /opacity variants should use the current palette, too.
const tint = (token) =>
  `color-mix(in srgb, var(--${token}) calc(<alpha-value> * 100%), transparent)`;

/** @type {import('tailwindcss').Config} */
module.exports = {
  darkMode: ["class"],
  content: ["./index.html", "./src/**/*.{ts,tsx}"],
  theme: {
    extend: {
      colors: {
        border: "var(--line)",
        input: "var(--border-strong)",
        ring: "var(--action-bg)",
        background: "var(--bg-app)",
        foreground: "var(--text-1)",
        subtle: tint("bg-subtle"),
        action: tint("action-bg"),
        app: tint("bg-app"),
        primary: { DEFAULT: "var(--action-bg)", foreground: "var(--action-fg)" },
        secondary: { DEFAULT: "var(--bg-selected)", foreground: "var(--text-1)" },
        muted: { DEFAULT: "var(--bg-subtle)", foreground: "var(--text-3)" },
        accent: { DEFAULT: "var(--action-soft)", foreground: "var(--action-text)" },
        card: { DEFAULT: "var(--bg-card)", foreground: "var(--text-1)" },
        popover: { DEFAULT: "var(--bg-card)", foreground: "var(--text-1)" },
      },
      borderRadius: {
        lg: "var(--radius)",
        md: "calc(var(--radius) - 2px)",
        sm: "calc(var(--radius) - 4px)",
      },
    },
  },
  plugins: [],
};
