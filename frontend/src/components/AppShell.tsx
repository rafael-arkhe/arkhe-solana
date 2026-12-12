import { useState, type FormEvent } from 'react';
import { Link, NavLink, Outlet, useLocation, useNavigate } from 'react-router-dom';
import {
  Coins,
  Cpu,
  Gauge,
  GitBranch,
  Hexagon,
  Layers,
  LayoutDashboard,
  Menu,
  Plus,
  PlusCircle,
  RotateCcw,
  Search,
  ShieldCheck,
  X,
} from 'lucide-react';
import { useArkheWorkspace } from '../context/useArkheWorkspace';
import ProvenanceInspectorDrawer from './ProvenanceInspectorDrawer';

const NAV_ITEMS = [
  { to: '/creator', label: 'Painel do Criador', icon: LayoutDashboard },
  { to: '/registration', label: 'Registrar Obra', icon: PlusCircle },
  { to: '/wormgraph', label: 'Proveniência WormGraph', icon: GitBranch },
  { to: '/royalties', label: 'Royalties & Blinks', icon: Coins },
  { to: '/architecture', label: 'Arquitetura', icon: Layers },
  { to: '/benchmark', label: 'Benchmark WebGPU', icon: Cpu },
] as const;

export default function AppShell() {
  const {
    studioName,
    works,
    mmrRoot,
    currentSlot,
    searchQuery,
    setSearchQuery,
    selectedWork,
    inspectorOpen,
    closeInspector,
    resetWorkspace,
  } = useArkheWorkspace();
  const [mobileNavOpen, setMobileNavOpen] = useState(false);
  const location = useLocation();
  const navigate = useNavigate();

  const isCreatorRoute = location.pathname === '/creator';
  const showDockedInspector = isCreatorRoute && inspectorOpen && Boolean(selectedWork);
  const showInspector = (isCreatorRoute || location.pathname === '/wormgraph') && inspectorOpen;

  const handleSearchSubmit = (event: FormEvent) => {
    event.preventDefault();
    if (!isCreatorRoute) {
      navigate('/creator');
    }
  };

  return (
    <div className="min-h-screen bg-surface-container-lowest text-on-background font-body-md antialiased dot-matrix overflow-x-hidden">
      {/* TopNavBar */}
      <header className="fixed top-0 left-0 right-0 z-50 flex items-center justify-between gap-3 px-4 lg:px-6 h-16 bg-surface-container border-b border-outline-variant/60">
        {/* Left Brand Mark + Mobile Menu */}
        <div className="flex items-center gap-3 lg:w-56 shrink-0">
          <button
            type="button"
            onClick={() => setMobileNavOpen((prev) => !prev)}
            aria-label="Alternar menu lateral"
            className="lg:hidden p-1.5 rounded-lg text-on-surface-variant hover:text-on-surface hover:bg-surface-container-high transition-colors"
          >
            {mobileNavOpen ? <X className="w-5 h-5" /> : <Menu className="w-5 h-5" />}
          </button>
          <Link to="/creator" className="flex items-center gap-3 group">
            <div className="w-8 h-8 rounded-lg bg-primary-container/20 border border-primary/40 flex items-center justify-center text-primary group-hover:border-tertiary/60 transition-colors">
              <Hexagon className="w-5 h-5" />
            </div>
            <span className="font-headline-sm text-lg font-semibold text-on-surface tracking-tight">
              Arkhe
            </span>
          </Link>
        </div>

        {/* Center Live Search Input */}
        <form onSubmit={handleSearchSubmit} className="flex-1 max-w-md mx-2">
          <div className="relative flex items-center">
            <Search className="w-4 h-4 text-outline absolute left-3 pointer-events-none" />
            <input
              type="text"
              value={searchQuery}
              onChange={(e) => setSearchQuery(e.target.value)}
              placeholder="Buscar obra ou hash BLAKE3..."
              aria-label="Buscar obra ou hash BLAKE3"
              className="w-full h-9 pl-9 pr-8 rounded-lg bg-surface-container-lowest border border-outline-variant/70 text-sm text-on-surface placeholder-outline focus:outline-none focus:border-tertiary focus:ring-0 transition-colors"
            />
            {searchQuery && (
              <button
                type="button"
                onClick={() => setSearchQuery('')}
                aria-label="Limpar busca"
                className="absolute right-2 p-0.5 rounded text-outline hover:text-on-surface"
              >
                <X className="w-3.5 h-3.5" />
              </button>
            )}
          </div>
        </form>

        {/* Right Actions */}
        <div className="flex items-center gap-2.5 shrink-0">
          <span
            data-testid="demo-data-badge"
            className="hidden sm:inline-flex items-center gap-1.5 px-2.5 py-1 rounded-md bg-surface-container-high border border-outline-variant/70 text-on-surface-variant text-xs font-medium"
          >
            <span className="w-1.5 h-1.5 rounded-full bg-primary" />
            Dados de Demonstração
          </span>
          <Link
            to="/benchmark"
            className="hidden md:inline-flex h-9 px-3.5 rounded-lg bg-surface-container-low border border-outline-variant/70 text-on-surface text-sm font-medium hover:bg-surface-container-high hover:border-outline transition-colors items-center gap-1.5"
          >
            <Gauge className="w-4 h-4 text-tertiary" />
            <span>Benchmark WebGPU</span>
          </Link>
          <Link
            to="/registration"
            className="h-9 px-3.5 lg:px-4 rounded-lg bg-primary-container text-on-primary-container text-sm font-medium hover:bg-inverse-primary transition-colors inline-flex items-center gap-1.5"
          >
            <Plus className="w-4 h-4" />
            <span className="hidden sm:inline">Registrar Nova Obra</span>
            <span className="sm:hidden">Registrar</span>
          </Link>
        </div>
      </header>

      {/* Mobile Sidebar Backdrop */}
      {mobileNavOpen && (
        <button
          type="button"
          aria-label="Fechar menu lateral"
          onClick={() => setMobileNavOpen(false)}
          className="fixed inset-0 top-16 z-30 bg-black/60 lg:hidden"
        />
      )}

      {/* Left SideNavBar */}
      <aside
        className={`fixed top-16 left-0 bottom-8 z-40 w-60 bg-surface-container border-r border-outline-variant/60 flex flex-col justify-between px-4 py-6 transition-transform duration-200 ${
          mobileNavOpen ? 'translate-x-0' : '-translate-x-full lg:translate-x-0'
        }`}
      >
        <nav aria-label="Navegação Principal" className="flex flex-col gap-1">
          {NAV_ITEMS.map(({ to, label, icon: Icon }) => (
            <NavLink
              key={to}
              to={to}
              onClick={() => setMobileNavOpen(false)}
              className={({ isActive }) =>
                isActive
                  ? 'flex items-center gap-3 px-3 py-2.5 rounded-r-lg border-l-2 border-secondary text-tertiary bg-surface-container-high/70 text-sm font-medium transition-colors'
                  : 'flex items-center gap-3 px-3 py-2.5 rounded-lg text-on-surface-variant hover:text-on-surface hover:bg-surface-container-high/50 text-sm font-medium transition-colors'
              }
            >
              {({ isActive }) => (
                <>
                  <Icon className={`w-5 h-5 shrink-0 ${isActive ? 'text-secondary' : ''}`} />
                  <span className="leading-snug">{label}</span>
                </>
              )}
            </NavLink>
          ))}
        </nav>

        {/* Bottom Studio Identity & Reset Demo */}
        <div className="pt-4 border-t border-outline-variant/60 space-y-3">
          <div className="flex items-center gap-3 px-2">
            <div className="w-8 h-8 rounded-full bg-surface-container-highest border border-outline-variant/70 flex items-center justify-center text-primary shrink-0">
              <ShieldCheck className="w-4 h-4" />
            </div>
            <div className="min-w-0">
              <p className="text-sm font-medium text-on-surface truncate">{studioName}</p>
              <p className="font-code-sm text-xs text-secondary truncate">Estado Local • Demo</p>
            </div>
          </div>
          <button
            type="button"
            onClick={resetWorkspace}
            className="w-full px-3 py-1.5 rounded-lg bg-surface-container-low border border-outline-variant/60 text-xs font-medium text-on-surface-variant hover:text-on-surface hover:border-outline transition-colors flex items-center justify-center gap-1.5"
          >
            <RotateCcw className="w-3.5 h-3.5" />
            <span>Restaurar Dados Demo</span>
          </button>
        </div>
      </aside>

      {/* Main Content Area */}
      <main
        className={`pt-16 pb-14 lg:pl-60 min-h-screen transition-[padding] duration-150 ${
          showDockedInspector ? 'xl:pr-[340px]' : ''
        }`}
      >
        <div className="p-5 lg:p-6 max-w-[1440px] mx-auto">
          <Outlet />
        </div>
      </main>

      {/* Provenance Inspector Drawer */}
      <ProvenanceInspectorDrawer
        work={selectedWork}
        mmrRoot={mmrRoot}
        open={showInspector}
        docked={showDockedInspector}
        onClose={closeInspector}
      />

      {/* StatusFooter */}
      <footer className="fixed bottom-0 left-0 right-0 z-50 h-8 bg-surface-container-lowest/95 backdrop-blur-md border-t border-outline-variant/50 px-4 flex items-center justify-between text-xs font-code-sm">
        <div className="flex items-center gap-3 min-w-0">
          <span className="text-on-surface font-medium truncate">
            FUNDAÇÃO ARKHE // MODO DEMONSTRAÇÃO LOCAL
          </span>
          <span className="hidden md:inline text-outline tabular-nums">
            SLOT #{currentSlot.toLocaleString('pt-BR')} • {works.length} obras
          </span>
        </div>
        <div className="flex items-center gap-4 shrink-0">
          <Link to="/wormgraph" className="text-secondary hover:underline">
            WormGraph MMR
          </Link>
          <Link to="/architecture" className="hidden sm:inline text-on-surface-variant hover:text-tertiary transition-colors">
            Arquitetura
          </Link>
          <Link to="/benchmark" className="text-on-surface-variant hover:text-tertiary transition-colors">
            Benchmark WebGPU
          </Link>
        </div>
      </footer>
    </div>
  );
}
