import { style } from "@vanilla-extract/css";
import { field } from "./Settings.css";

export const checkboxRow = style({
  display: "flex",
  alignItems: "center",
  gap: "8px",
  fontSize: "0.9rem",
  color: "#374151",
});

export const enabledRow = style([checkboxRow, { fontWeight: 600 }]);

export const tierList = style({
  display: "grid",
  gap: "8px",
});

export const inlineRow = style({
  display: "flex",
  flexWrap: "wrap",
  alignItems: "center",
  gap: "8px",
  fontSize: "0.9rem",
  color: "#374151",
});

export const numberInput = style({
  width: "120px",
});

export const accountDetail = style({
  margin: 0,
  fontSize: "0.85rem",
  color: "#374151",
});

export const pendingRemoval = style({
  flex: "1 1 auto",
  fontSize: "0.9rem",
  color: "#b45309",
});

export const tierFieldset = style([field, { minWidth: 0, margin: 0, padding: 0, border: "none" }]);

/** A legend sits outside a fieldset's grid, so it needs its own gap below. */
export const tierLegend = style({
  padding: 0,
  marginBottom: "6px",
});
