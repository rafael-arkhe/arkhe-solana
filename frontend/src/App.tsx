import { ThemeProvider } from '@arkhe/ui/shell';
import { type ComponentType, lazy, Suspense } from 'react';
import { BrowserRouter, Navigate, Route, Routes, useLocation } from 'react-router-dom';
import { AppShell } from './components/AppShell';
import CreatorDashboard from './pages/CreatorDashboard';
import type { ChainRecoveryUiState } from './solana/chainRecoveryState';
import { SolanaProvider } from './solana/SolanaProvider';
import { formatRouteLoadingLabel, SOLANA_STATUS_MESSAGES } from './solana/statusMessages';

const FullstackArchitecture = lazy(() => import('./pages/FullstackArchitecture'));
const ProvenanceWormgraph = lazy(() => import('./pages/ProvenanceWormgraph'));
const RoyaltiesSolanaBlinks = lazy(() => import('./pages/RoyaltiesSolanaBlinks'));
const WorkRegistrationC2Pa = lazy(() => import('./pages/WorkRegistrationC2Pa'));
const WebGPUBenchmarkPage = lazy(() => import('./ui/pages/WebGPUBenchmarkPage'));

export interface RouteLoadingFallbackProps {
  label?: string;
}

export function RouteLoadingFallback({
  label = SOLANA_STATUS_MESSAGES.routing.defaultLoadingLabel,
}: RouteLoadingFallbackProps) {
  return (
    <div
      role="status"
      aria-live="polite"
      aria-busy="true"
      className="bg-surface-container-low border border-outline-variant rounded-xl p-6 flex items-center gap-3 text-sm text-on-surface-variant"
    >
      <span
        aria-hidden="true"
        className="inline-block w-4 h-4 rounded-full border-2 border-primary border-t-transparent animate-spin shrink-0"
      />
      <span>{label}</span>
    </div>
  );
}

export interface LazyRouteDefinition {
  path: '/architecture' | '/wormgraph' | '/royalties' | '/registration' | '/benchmark';
  label: string;
  Component: ComponentType;
}

export const LAZY_ROUTES: readonly LazyRouteDefinition[] = [
  {
    path: '/architecture',
    label: SOLANA_STATUS_MESSAGES.routing.routeLabels.architecture,
    Component: FullstackArchitecture,
  },
  {
    path: '/wormgraph',
    label: SOLANA_STATUS_MESSAGES.routing.routeLabels.wormgraph,
    Component: ProvenanceWormgraph,
  },
  {
    path: '/royalties',
    label: SOLANA_STATUS_MESSAGES.routing.routeLabels.royalties,
    Component: RoyaltiesSolanaBlinks,
  },
  {
    path: '/registration',
    label: SOLANA_STATUS_MESSAGES.routing.routeLabels.registration,
    Component: WorkRegistrationC2Pa,
  },
  {
    path: '/benchmark',
    label: SOLANA_STATUS_MESSAGES.routing.routeLabels.benchmark,
    Component: WebGPUBenchmarkPage,
  },
];

function CreatorRedirect() {
  const location = useLocation();
  return <Navigate to={{ pathname: '/creator', search: location.search }} replace />;
}

export interface AppRoutesProps {
  recoveryStateOverride?: ChainRecoveryUiState;
}

export function AppRoutes({ recoveryStateOverride }: AppRoutesProps = {}) {
  return (
    <Routes>
      <Route element={<AppShell recoveryStateOverride={recoveryStateOverride} />}>
        <Route path="/" element={<CreatorRedirect />} />
        <Route path="/creator" element={<CreatorDashboard />} />
        {LAZY_ROUTES.map(({ path, label, Component }) => (
          <Route
            key={path}
            path={path}
            element={
              <Suspense fallback={<RouteLoadingFallback label={formatRouteLoadingLabel(label)} />}>
                <Component />
              </Suspense>
            }
          />
        ))}
        <Route path="*" element={<CreatorRedirect />} />
      </Route>
    </Routes>
  );
}

function App() {
  return (
    <ThemeProvider defaultTheme="dark">
      <BrowserRouter>
        <SolanaProvider>
          <AppRoutes />
        </SolanaProvider>
      </BrowserRouter>
    </ThemeProvider>
  );
}

export default App;
