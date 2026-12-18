import { ThemeProvider } from '@arkhe/ui/shell';
import { lazy, type ReactNode, Suspense } from 'react';
import { BrowserRouter, Navigate, Route, Routes, useLocation } from 'react-router-dom';
import { AppShell } from './components/AppShell';
import { SolanaProvider } from './solana/SolanaProvider';

const CreatorDashboard = lazy(() => import('./pages/CreatorDashboard'));
const FullstackArchitecture = lazy(() => import('./pages/FullstackArchitecture'));
const ProvenanceWormgraph = lazy(() => import('./pages/ProvenanceWormgraph'));
const RoyaltiesSolanaBlinks = lazy(() => import('./pages/RoyaltiesSolanaBlinks'));
const WorkRegistrationC2Pa = lazy(() => import('./pages/WorkRegistrationC2Pa'));
const WebGPUBenchmarkPage = lazy(() => import('./ui/pages/WebGPUBenchmarkPage'));

function RouteLoadingFallback() {
  return (
    <div
      role="status"
      aria-live="polite"
      className="bg-surface-container-low border border-outline-variant rounded-xl p-6 text-sm text-on-surface-variant"
    >
      Carregando página...
    </div>
  );
}

function LazyRoute({ children }: { children: ReactNode }) {
  return <Suspense fallback={<RouteLoadingFallback />}>{children}</Suspense>;
}

function CreatorRedirect() {
  const location = useLocation();
  return <Navigate to={{ pathname: '/creator', search: location.search }} replace />;
}

function App() {
  return (
    <ThemeProvider defaultTheme="dark">
      <BrowserRouter>
        <SolanaProvider>
          <Routes>
            <Route element={<AppShell />}>
              <Route path="/" element={<CreatorRedirect />} />
              <Route
                path="/creator"
                element={
                  <LazyRoute>
                    <CreatorDashboard />
                  </LazyRoute>
                }
              />
              <Route
                path="/architecture"
                element={
                  <LazyRoute>
                    <FullstackArchitecture />
                  </LazyRoute>
                }
              />
              <Route
                path="/wormgraph"
                element={
                  <LazyRoute>
                    <ProvenanceWormgraph />
                  </LazyRoute>
                }
              />
              <Route
                path="/royalties"
                element={
                  <LazyRoute>
                    <RoyaltiesSolanaBlinks />
                  </LazyRoute>
                }
              />
              <Route
                path="/registration"
                element={
                  <LazyRoute>
                    <WorkRegistrationC2Pa />
                  </LazyRoute>
                }
              />
              <Route
                path="/benchmark"
                element={
                  <LazyRoute>
                    <WebGPUBenchmarkPage />
                  </LazyRoute>
                }
              />
              <Route path="*" element={<CreatorRedirect />} />
            </Route>
          </Routes>
        </SolanaProvider>
      </BrowserRouter>
    </ThemeProvider>
  );
}

export default App;
