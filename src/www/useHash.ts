import React from "react";

function readHash(): string {
  const rawHash = window.location.hash.replace(/^#/, "");
  if (!rawHash) {
    return "";
  }
  try {
    return decodeURIComponent(rawHash);
  } catch {
    return "";
  }
}

export function useHash(): [string, (newHash: string) => void] {
  const [hash, setHash] = React.useState(readHash);

  React.useEffect(() => {
    const handleHashChange = () => {
      setHash(readHash());
    };

    window.addEventListener("hashchange", handleHashChange);
    window.addEventListener("popstate", handleHashChange);
    return () => {
      window.removeEventListener("hashchange", handleHashChange);
      window.removeEventListener("popstate", handleHashChange);
    };
  }, []);

  const setter = React.useCallback((newHash: string) => {
    const encodedHash = newHash ? `#${encodeURIComponent(newHash)}` : "";
    const nextUrl = `${window.location.pathname}${window.location.search}${encodedHash}`;
    const currentUrl = `${window.location.pathname}${window.location.search}${window.location.hash}`;
    if (
      nextUrl !== currentUrl ||
      (!encodedHash && window.location.href.endsWith("#"))
    ) {
      window.history.pushState(null, "", nextUrl);
    }
    setHash(newHash);
  }, []);

  return [hash, setter];
}

