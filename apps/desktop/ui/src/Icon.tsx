const paths = {
  add: "M12 5v14M5 12h14",
  close: "m6 6 12 12M18 6 6 18",
  leftPanel: "M5 4h14q2 0 2 2v12q0 2-2 2H5q-2 0-2-2V6q0-2 2-2ZM9 4v16",
  rightPanel: "M5 4h14q2 0 2 2v12q0 2-2 2H5q-2 0-2-2V6q0-2 2-2Zm10 0v16",
  search: "M18 10.5a7.5 7.5 0 1 1-15 0 7.5 7.5 0 1 1 15 0ZM16 16l5 5",
  file: "M6 3h8l5 5v13H5V3h1Zm8 0v6h5M8 13h8M8 17h6",
  folder: "M3 18V6a2 2 0 0 1 2-2h5l2.5 3H19a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z",
  down: "m6 9 6 6 6-6",
  right: "m9 6 6 6-6 6",
  up: "M12 20V4m-7 7 7-7 7 7",
  shield: "M12 2 4 5.5v6.2c0 5.1 4.9 8.5 8 10.3 3.1-1.8 8-5.2 8-10.3V5.5ZM9 12l2 2 4-4",
  tree: "M10 3h4v4h-4zM3 17h5v4H3zm13 0h5v4h-5zM12 7v5m-6.5 5v-5h13v5",
  code: "m7 7-5 5 5 5M17 7l5 5-5 5M14 4l-4 16",
  flask: "M8 3h8m-6 0v6L4 19a1.4 1.4 0 0 0 1.2 2H19a1.4 1.4 0 0 0 1.2-2L14 9V3M7 14h10",
  settings: "M10 2h4l.7 2.6 2 .9L19 4.2 21.8 7l-1.3 2.3.9 2L23 12v2l-2.4.7-.9 2 1 2-2.7 2.6-2.2-1.2-1.6.7L14 22h-4l-.6-2-2-.9-2.3 1.1-2.6-2.8 1.3-2.3-.8-2L1.5 13v-3L4 9.3l.6-1.7-1-1.9 2.8-2.3 1.9 1.2L10 4ZM15.5 12a3.5 3.5 0 1 0-7 0 3.5 3.5 0 0 0 7 0Z",
  sun: "M16.5 12a4.5 4.5 0 1 1-9 0 4.5 4.5 0 1 1 9 0ZM12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.5 1.5m11 11L19 19M5 19l1.5-1.5m11-11L19 5",
  moon: "M20.8 14A9 9 0 0 1 10 3.2 9 9 0 1 0 20.8 14Z",
  laptop: "M4 17V6q0-1 1-1h14q1 0 1 1v11M2 17h20l-1 2H3z",
  message: "M5 4h14q2 0 2 2v10q0 2-2 2H9l-6 3V6q0-2 2-2Z",
  stop: "M6 6H18V18H6Z",
  layers: "m2 8 10-5 10 5-10 5L2 8Zm0 4 10 5 10-5M2 16l10 5 10-5",
  edit: "M14 5H5q-2 0-2 2v12q0 2 2 2h12q2 0 2-2v-9M9 15l1-4 9-9 3 3-9 9-4 1Z",
};

export function Icon({ name, size = 18 }: { name: keyof typeof paths; size?: number }) {
  return (
    <svg aria-hidden="true" width={size} height={size} viewBox="0 0 24 24"
      fill={name === "stop" ? "currentColor" : "none"} stroke="currentColor"
      strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round">
      <path d={paths[name]} />
    </svg>
  );
}
