import { style } from "@vanilla-extract/css";

export const copyField = style({
  display: "grid",
  gap: "6px",
});

export const copyFieldRow = style({
  display: "flex",
  gap: "8px",
});

export const copyFieldInput = style({
  flex: 1,
  minWidth: 0,
});
