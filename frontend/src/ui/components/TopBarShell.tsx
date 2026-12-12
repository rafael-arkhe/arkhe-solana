import { useEffect, useRef, useState } from 'react';
import { Link, NavLink, Outlet, useLocation } from 'react-router-dom';

const PRIMARY_TABS = [
  { to: '/creator', label: 'Painel' },
  { to: '/registration', label: 'Registrar Obra' },
  { to: '/benchmark', label: 'Benchmark WebGPU' },
] as const;

const PREVIEW_ROUTES = [
  { to: '/architecture', label: 'Arquitetura Fullstack', badge: 'prévia' },
  { to: '/wormgraph', label: 'WormGraph de Proveniência', badge: 'prévia' },
  { to: '/royalties', label: 'Royalties & Blinks', badge: 'prévia' },
] as const;

export default function TopBarShell() {
  const [openedPath, setOpenedPath] = useState<string | null>(null);
  const dropdownRef = useRef<HTMLDivElement>(null);
  const location = useLocation();
  const menuOpen = openedPath === location.pathname;

  const isPreviewActive = PREVIEW_ROUTES.some((route) =>
    location.pathname.startsWith(route.to)
  );

  useEffect(() => {
    if (!menuOpen) return;

    const handleClickOutside = (event: MouseEvent) => {
      if (
        dropdownRef.current &&
        !dropdownRef.current.contains(event.target as Node)
      ) {
        setOpenedPath(null);
      }
    };

    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        setOpenedPath(null);
      }
    };

    document.addEventListener('mousedown', handleClickOutside);
    document.addEventListener('keydown', handleKeyDown);
    return () => {
      document.removeEventListener('mousedown', handleClickOutside);
      document.removeEventListener('keydown', handleKeyDown);
    };
  }, [menuOpen]);

  return (
    <div className="min-h-screen bg-surface text-on-surface dot-matrix font-body-md antialiased selection:bg-primary-container selection:text-on-primary-container">
      <header className="sticky top-0 z-50 border-b border-outline-variant/40 bg-surface-container-low/95 backdrop-blur-md">
        <div className="max-w-7xl mx-auto h-16 px-4 sm:px-6 flex items-center justify-between gap-4">
          <Link
            to="/creator"
            className="flex items-center gap-2.5 shrink-0 group focus:outline-none"
          >
            <div className="w-8 h-8 rounded-lg bg-primary-container/20 border border-primary/40 flex items-center justify-center text-primary group-hover:border-tertiary/70 transition-colors">
              <span className="material-symbols-outlined text-[20px]">
                deployed_code
              </span>
            </div>
            <span className="font-headline-md text-lg font-bold tracking-tight text-on-surface">
              Arkhe
            </span>
          </Link>

          <nav
            aria-label="Navegação principal"
            className="hidden md:flex items-center gap-6 h-full"
          >
            {PRIMARY_TABS.map((tab) => (
              <NavLink
                key={tab.to}
                to={tab.to}
                className={({ isActive }) =>
                  `relative h-full flex items-center text-sm font-medium transition-colors ${
                    isActive
                      ? 'text-tertiary font-semibold'
                      : 'text-on-surface-variant hover:text-on-surface'
                  }`
                }
              >
                {({ isActive }) => (
                  <>
                    <span>{tab.label}</span>
                    {isActive && (
                      <span className="absolute bottom-0 left-0 right-0 h-0.5 bg-tertiary rounded-t-full" />
                    )}
                  </>
                )}
              </NavLink>
            ))}

            <div className="relative" ref={dropdownRef}>
              <button
                type="button"
                aria-expanded={menuOpen}
                aria-haspopup="menu"
                onClick={() =>
                  setOpenedPath((prev) =>
                    prev === location.pathname ? null : location.pathname
                  )
                }
                className={`flex items-center gap-1 text-sm font-medium py-1.5 px-2.5 rounded-lg transition-colors ${
                  isPreviewActive || menuOpen
                    ? 'text-tertiary bg-surface-container-high/70'
                    : 'text-outline hover:text-on-surface-variant hover:bg-surface-container-high/50'
                }`}
              >
                <span>Prévias do Protocolo</span>
                <span
                  className={`material-symbols-outlined text-[18px] transition-transform ${
                    menuOpen ? 'rotate-180' : ''
                  }`}
                >
                  expand_more
                </span>
              </button>

              {menuOpen && (
                <div
                  role="menu"
                  className="absolute right-0 mt-2 w-64 rounded-xl bg-surface-container border border-outline-variant/60 py-1.5 shadow-xl shadow-black/40 z-50"
                >
                  <div className="px-3.5 py-1.5 border-b border-outline-variant/30 mb-1">
                    <span className="font-code-sm text-[11px] uppercase tracking-wider text-outline">
                      Visualizações somente leitura
                    </span>
                  </div>
                  {PREVIEW_ROUTES.map((item) => (
                    <NavLink
                      key={item.to}
                      to={item.to}
                      role="menuitem"
                      className={({ isActive }) =>
                        `flex items-center justify-between px-3.5 py-2 text-xs transition-colors ${
                          isActive
                            ? 'bg-surface-container-high text-tertiary font-medium'
                            : 'text-on-surface-variant hover:text-on-surface hover:bg-surface-container-high'
                        }`
                      }
                    >
                      <span>{item.label}</span>
                      <span className="font-code-sm text-[11px] text-primary bg-primary-container/15 border border-primary/25 px-1.5 py-0.5 rounded">
                        {item.badge}
                      </span>
                    </NavLink>
                  ))}
                </div>
              )}
            </div>
          </nav>

          <div className="flex items-center gap-3 shrink-0">
            <div className="hidden sm:flex items-center gap-2 px-3 py-1 rounded-full bg-surface-container border border-outline-variant/40">
              <span className="w-1.5 h-1.5 rounded-full bg-secondary" />
              <span className="font-code-sm text-xs text-on-surface-variant">
                Modo Local
              </span>
            </div>
            <div
              className="flex items-center gap-2 pl-2 pr-3 py-1 rounded-full bg-surface-container border border-outline-variant/50"
              title="Operador Local (Solana)"
            >
              <div className="w-6 h-6 rounded-full bg-primary-container/25 border border-primary/40 flex items-center justify-center text-primary">
                <span className="material-symbols-outlined text-[16px]">
                  person
                </span>
              </div>
              <span className="hidden sm:inline text-xs font-medium text-on-surface">
                Operador Local
              </span>
            </div>
          </div>
        </div>

        {/* Compact mobile navigation row */}
        <nav
          aria-label="Navegação móvel"
          className="md:hidden border-t border-outline-variant/30 px-4 py-2 flex items-center gap-2 overflow-x-auto custom-scrollbar"
        >
          {PRIMARY_TABS.map((tab) => (
            <NavLink
              key={tab.to}
              to={tab.to}
              className={({ isActive }) =>
                `shrink-0 px-3 py-1.5 rounded-lg text-xs font-medium transition-colors ${
                  isActive
                    ? 'bg-surface-container-high text-tertiary border border-tertiary/40'
                    : 'text-on-surface-variant hover:text-on-surface bg-surface-container/60'
                }`
              }
            >
              {tab.label}
            </NavLink>
          ))}
          {PREVIEW_ROUTES.map((item) => (
            <NavLink
              key={item.to}
              to={item.to}
              className={({ isActive }) =>
                `shrink-0 px-3 py-1.5 rounded-lg text-xs font-medium transition-colors ${
                  isActive
                    ? 'bg-surface-container-high text-primary border border-primary/40'
                    : 'text-outline hover:text-on-surface bg-surface-container/40'
                }`
              }
            >
              {item.label}
            </NavLink>
          ))}
        </nav>
      </header>

      <main className="py-8 px-4 sm:px-6">
        <div className="max-w-7xl mx-auto">
          <Outlet />
        </div>
      </main>
    </div>
  );
}
