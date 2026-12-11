import { globalStyle, style } from "@vanilla-extract/css";

export const listHeading = style({
  margin: "28px 0 8px",
  fontSize: "1rem",
});

/** Lets the wide tables scroll sideways on narrow screens instead of the page. */
export const tableScroll = style({
  width: "100%",
  overflowX: "auto",
  marginBottom: "12px",
});

export const affiliatesTable = style({
  width: "100%",
  borderCollapse: "collapse",
  fontSize: "0.85rem",
});

globalStyle(`${affiliatesTable} th, ${affiliatesTable} td`, {
  padding: "8px 10px",
  borderBottom: "1px solid #f1f5f9",
  textAlign: "left",
  verticalAlign: "top",
  whiteSpace: "nowrap",
});

globalStyle(`${affiliatesTable} thead th`, {
  background: "#f8fafc",
  fontSize: "0.72rem",
  fontWeight: 700,
  color: "#4b5563",
  textTransform: "uppercase",
  letterSpacing: "0.02em",
});

export const numberCell = style({
  textAlign: "right",
  fontVariantNumeric: "tabular-nums",
});

export const secondaryText = style({
  display: "block",
  color: "#6b7280",
  fontSize: "0.78rem",
});

export const failedText = style({
  color: "#dc2626",
});
