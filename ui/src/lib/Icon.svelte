<script lang="ts" module>
  // Minimal stroke icon set (24×24), drawn for Luhave. No icon font, no network.
  const paths = {
    home: "M3 10.5 12 3l9 7.5V20a1 1 0 0 1-1 1h-5v-6H9v6H4a1 1 0 0 1-1-1z",
    clips: "M4 5h16a1 1 0 0 1 1 1v12a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1z M10 9.2v5.6l4.6-2.8z",
    screenshots: "M4 5h16a1 1 0 0 1 1 1v12a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1z M3.5 16l5-5 4 4 3-3 5 5 M15.5 8.5h.01",
    recording: "M12 3a9 9 0 1 0 0 18a9 9 0 1 0 0-18z M12 8.5a3.5 3.5 0 1 0 0 7a3.5 3.5 0 1 0 0-7z",
    games: "M7 7.5h10a4.5 4.5 0 0 1 4.5 4.5v1.5a3 3 0 0 1-5.5 1.6L15 13.5H9l-1 1.6a3 3 0 0 1-5.5-1.6V12A4.5 4.5 0 0 1 7 7.5z M7.5 10v3.5 M5.75 11.75h3.5 M15.5 11h.01 M17.5 12.5h.01",
    settings: "M4 6h9 M17 6h3 M15 4v4 M4 12h3 M11 12h9 M9 10v4 M4 18h11 M19 18h1 M17 16v4",
    folder: "M3.5 6.5a1 1 0 0 1 1-1h4.6l2 2h8.4a1 1 0 0 1 1 1v9a1 1 0 0 1-1 1h-15a1 1 0 0 1-1-1z",
    search: "M10.5 4a6.5 6.5 0 1 0 0 13a6.5 6.5 0 1 0 0-13z M15.5 15.5 20 20",
    star: "M12 3.8l2.5 5.1 5.6.8-4 4 .9 5.6L12 16.6l-5 2.7.9-5.6-4-4 5.6-.8z",
    collapse: "M15 6l-6 6 6 6",
    expand: "M9 6l6 6-6 6",
    drive: "M4 14h16v4a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1z M4 14l2.5-8h11L20 14 M16.5 16.5h.01",
    chip: "M7 7h10v10H7z M10 3v4 M14 3v4 M10 17v4 M14 17v4 M3 10h4 M3 14h4 M17 10h4 M17 14h4",
    play: "M7 4.5v15l12-7.5z",
    pause: "M8 5v14 M16 5v14",
    volume: "M4 9.5v5h3.5L12 18.5v-13L7.5 9.5z M15.5 9a4.5 4.5 0 0 1 0 6 M18 6.5a8 8 0 0 1 0 11",
    muted: "M4 9.5v5h3.5L12 18.5v-13L7.5 9.5z M16 9.5l5 5 M21 9.5l-5 5",
    fullscreen: "M4 9V4h5 M15 4h5v5 M20 15v5h-5 M9 20H4v-5",
    trim: "M6 4v16 M18 4v16 M6 12h12 M3 4h3 M3 20h3 M18 4h3 M18 20h3",
    paw: "M12 12.2c-2.9 0-5.6 2.7-5.6 5.1 0 1.600 1.200 2.500 2.700 2.500 1.100 0 1.900-.5 2.900-.5s1.800.5 2.900.5c1.500 0 2.700-.9 2.700-2.500 0-2.400-2.700-5.100-5.600-5.100z M9 4a1.700 2.300 0 1 0 0 4.600a1.700 2.300 0 1 0 0-4.600z M15 4a1.700 2.300 0 1 0 0 4.600a1.700 2.300 0 1 0 0-4.600z M4.600 8.800a1.600 2.100 0 1 0 0 4.200a1.600 2.100 0 1 0 0-4.200z M19.400 8.800a1.600 2.100 0 1 0 0 4.200a1.600 2.100 0 1 0 0-4.200z",
    info: "M12 3a9 9 0 1 0 0 18a9 9 0 1 0 0-18z M12 11v5 M12 7.5h.01",
  } as const;

  export type IconName = keyof typeof paths;
</script>

<script lang="ts">
  let { name, size = 18 }: { name: IconName; size?: number } = $props();
</script>

<svg
  width={size}
  height={size}
  viewBox="0 0 24 24"
  fill="none"
  stroke="currentColor"
  stroke-width="1.7"
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"
>
  <path d={paths[name]} />
</svg>
