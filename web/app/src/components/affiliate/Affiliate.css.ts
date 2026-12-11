import { style } from "@vanilla-extract/css";

export const membershipHeader = style({
  display: "flex",
  flexWrap: "wrap",
  alignItems: "center",
  gap: "8px",
  marginBottom: "4px",
});

const tag = style({
  padding: "2px 8px",
  borderRadius: "999px",
  fontSize: "0.75rem",
  fontWeight: 600,
});

export const openTag = style([tag, { background: "#dcfce7", color: "#166534" }]);

export const closedTag = style([tag, { background: "#f3f4f6", color: "#4b5563" }]);

export const facts = style({
  display: "grid",
  gridTemplateColumns: "repeat(auto-fill, minmax(140px, 1fr))",
  gap: "12px",
  margin: "16px 0",
});

export const fact = style({
  display: "grid",
  gap: "2px",
  margin: 0,
});

export const factLabel = style({
  fontSize: "0.78rem",
  color: "#6b7280",
});

export const factValue = style({
  margin: 0,
  fontSize: "1.05rem",
  fontWeight: 600,
  fontVariantNumeric: "tabular-nums",
});

export const payoutSetup = style({
  display: "flex",
  flexWrap: "wrap",
  alignItems: "flex-end",
  gap: "8px",
  margin: "8px 0",
});

export const termsText = style({
  margin: "0 0 4px",
  fontSize: "0.95rem",
});
