(() => {
  "use strict";

  const root = document.documentElement;
  const THEME_KEY = "tucano-landing-theme";

  // 1. Alternância de tema (Dark / Light com tokens exatos de src/theme.rs)
  const themeToggle = document.getElementById("theme-toggle");
  const themeLabel = document.getElementById("theme-toggle-label");
  const tokenHexNodes = document.querySelectorAll(".token-hex");

  function applyTheme(mode) {
    const valid = mode === "light" ? "light" : "dark";
    root.setAttribute("data-theme", valid);

    if (themeToggle) {
      themeToggle.setAttribute("aria-pressed", String(valid === "light"));
    }
    if (themeLabel) {
      themeLabel.textContent = valid === "light" ? "Claro" : "Escuro";
    }

    tokenHexNodes.forEach((node) => {
      const hex = node.getAttribute(valid === "light" ? "data-light" : "data-dark");
      if (hex) node.textContent = hex;
    });
  }

  const savedTheme = (() => {
    try {
      return localStorage.getItem(THEME_KEY);
    } catch {
      return null;
    }
  })();

  if (savedTheme === "light" || savedTheme === "dark") {
    applyTheme(savedTheme);
  } else {
    applyTheme("dark");
  }

  if (themeToggle) {
    themeToggle.addEventListener("click", () => {
      const next = root.getAttribute("data-theme") === "dark" ? "light" : "dark";
      applyTheme(next);
      try {
        localStorage.setItem(THEME_KEY, next);
      } catch {
        // Ignora caso storage esteja bloqueado
      }
    });
  }

  // 2. Menu mobile
  const mobileMenuBtn = document.getElementById("mobile-menu-btn");
  const mobileNav = document.getElementById("mobile-nav");

  if (mobileMenuBtn && mobileNav) {
    mobileMenuBtn.addEventListener("click", () => {
      const isOpen = !mobileNav.hidden;
      mobileNav.hidden = isOpen;
      mobileMenuBtn.setAttribute("aria-expanded", String(!isOpen));
    });

    mobileNav.querySelectorAll("a").forEach((link) => {
      link.addEventListener("click", () => {
        mobileNav.hidden = true;
        mobileMenuBtn.setAttribute("aria-expanded", "false");
      });
    });
  }

  // 3. Prévia interativa: abas do painel lateral (src/model.rs PanelTab)
  const panelTabs = document.querySelectorAll(".panel-tab");
  const tabPanes = document.querySelectorAll(".tab-pane");

  panelTabs.forEach((tab) => {
    tab.addEventListener("click", () => {
      const targetId = "tab-" + tab.getAttribute("data-tab");

      panelTabs.forEach((btn) => {
        const active = btn === tab;
        btn.classList.toggle("active", active);
        btn.setAttribute("aria-selected", String(active));
      });

      tabPanes.forEach((pane) => {
        const active = pane.id === targetId;
        pane.classList.toggle("active", active);
        pane.hidden = !active;
      });
    });
  });

  // 4. Prévia interativa: modos de operação (src/model.rs Mode)
  const modeDescriptions = {
    auto: 'ID ACP: <code>auto</code> — executa o turno com fluxo autônomo padrão.',
    "accept-edits": 'ID ACP: <code>accept-edits</code> — aplica edições mantendo controle sobre ações externas.',
    default: 'ID ACP: <code>default</code> — revisa cada etapa e permissão com confirmação explícita.',
    plan: 'ID ACP: <code>plan</code> — prioriza estruturação e planejamento antes de executar mudanças.'
  };

  const modeButtons = document.querySelectorAll(".pill-btn[data-mode]");
  const modeDescEl = document.getElementById("mode-description");

  modeButtons.forEach((btn) => {
    btn.addEventListener("click", () => {
      const mode = btn.getAttribute("data-mode");
      modeButtons.forEach((item) => {
        const active = item === btn;
        item.classList.toggle("active", active);
        item.setAttribute("aria-pressed", String(active));
      });

      if (modeDescEl && mode && modeDescriptions[mode]) {
        modeDescEl.innerHTML = modeDescriptions[mode];
      }
    });
  });

  // 5. Prévia interativa: níveis de esforço (src/agy.rs effort_label_pt)
  const effortButtons = document.querySelectorAll(".effort-btn[data-effort]");
  const effortTag = document.getElementById("effort-tag");

  effortButtons.forEach((btn) => {
    btn.addEventListener("click", () => {
      const effort = btn.getAttribute("data-effort");
      effortButtons.forEach((item) => {
        const active = item === btn;
        item.classList.toggle("active", active);
        item.setAttribute("aria-pressed", String(active));
      });

      if (effortTag && effort) {
        effortTag.textContent = "effort: " + effort;
      }
    });
  });

  // 6. Copiar comandos oficiais
  const copyButtons = document.querySelectorAll(".copy-btn[data-copy]");

  copyButtons.forEach((btn) => {
    btn.addEventListener("click", async () => {
      const text = btn.getAttribute("data-copy");
      const label = btn.querySelector("span");
      if (!text) return;

      let copied = false;
      if (navigator.clipboard && navigator.clipboard.writeText) {
        try {
          await navigator.clipboard.writeText(text);
          copied = true;
        } catch {
          copied = false;
        }
      }

      if (!copied) {
        const textarea = document.createElement("textarea");
        textarea.value = text;
        textarea.setAttribute("readonly", "");
        textarea.style.position = "fixed";
        textarea.style.opacity = "0";
        document.body.appendChild(textarea);
        textarea.select();
        try {
          copied = document.execCommand("copy");
        } catch {
          copied = false;
        }
        document.body.removeChild(textarea);
      }

      if (copied && label) {
        const original = label.textContent;
        btn.classList.add("copied");
        label.textContent = "Copiado";
        setTimeout(() => {
          btn.classList.remove("copied");
          label.textContent = original;
        }, 1800);
      }
    });
  });
})();
