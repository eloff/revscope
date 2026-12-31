/// <reference types="solid-js" />
import revscopeLogo from "../../assets/revscope-logo.svg";
import { filtersBarBrandLink, filtersBarLogoImage } from "./DashboardFilters.css";

/** The logo at the start of the dashboard's top bar. */
export default function DashboardBrand() {
  return (
    <a href="/" class={filtersBarBrandLink} aria-label="RevScope home">
      <img
        class={filtersBarLogoImage}
        src={revscopeLogo.src}
        width={revscopeLogo.width}
        height={revscopeLogo.height}
        alt=""
      />
    </a>
  );
}
