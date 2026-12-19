import { ThemeProvider } from '@arkhe/ui/shell';
import { type ComponentType, lazy, Suspense } from 'react';
import { BrowserRouter, Navigate, Route, Routes, useLocation } from 'react-router-dom';
import { MAX_SOLANA_PACKET_BYTES, type ReplicationAnchorEnvelope } from './anchor/client';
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

export interface ReplicationAnchorReceiptPanelProps {
  envelope?: ReplicationAnchorEnvelope | null;
  error?: Error | null;
}

export function ReplicationAnchorReceiptPanel({
  envelope,
  error,
}: ReplicationAnchorReceiptPanelProps) {
  if (!envelope && !error) {
    return null;
  }

  return (
    <section
      aria-label="Recibo Compacto de Ancoragem de Replicação"
      className="bg-surface-container-low border border-outline-variant rounded-xl p-4 sm:p-5 space-y-3 text-sm text-on-surface"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 className="text-base font-semibold text-on-surface">
          Recibo Compacto de Ancoragem de Replicação
        </h2>
        {error ? (
          <span className="inline-flex items-center rounded-md bg-error-container px-2.5 py-0.5 text-xs font-medium text-on-error-container">
            HOLD — Envelope Excedido
          </span>
        ) : envelope ? (
          <span className="inline-flex items-center rounded-md bg-surface-container-high px-2.5 py-0.5 text-xs font-mono text-on-surface">
            {envelope.serializedBytes} / {envelope.maxPacketBytes} bytes (DERIVADO)
          </span>
        ) : null}
      </div>

      {error ? (
        <div
          role="alert"
          className="rounded-lg border border-error/40 bg-error-container/30 p-3 text-xs text-on-error-container"
        >
          {error.message}
        </div>
      ) : null}

      {envelope ? (
        <dl className="grid grid-cols-1 gap-2 text-xs sm:grid-cols-2">
          <div className="sm:col-span-2">
            <dt className="text-on-surface-variant">Hash do Manifesto (manifestHash)</dt>
            <dd
              className="font-mono break-all text-on-surface"
              data-testid="replication-manifest-hash"
            >
              {envelope.manifestHashHex}
            </dd>
          </div>
          <div className="sm:col-span-2">
            <dt className="text-on-surface-variant">
              Raiz do Conjunto de Replicadores (replicatorSetRoot)
            </dt>
            <dd className="font-mono break-all text-on-surface" data-testid="replication-set-root">
              {envelope.replicatorSetRootHex}
            </dd>
          </div>
          <div className="sm:col-span-2">
            <dt className="text-on-surface-variant">Hash do Veredito (verdictHash)</dt>
            <dd
              className="font-mono break-all text-on-surface"
              data-testid="replication-verdict-hash"
            >
              {envelope.verdictHashHex}
            </dd>
          </div>
          <div>
            <dt className="text-on-surface-variant">Época (epoch)</dt>
            <dd className="font-mono text-on-surface" data-testid="replication-epoch">
              {envelope.receipt.epoch.toString()}
            </dd>
          </div>
          <div>
            <dt className="text-on-surface-variant">Quórum Independente (quorumCount)</dt>
            <dd className="font-mono text-on-surface" data-testid="replication-quorum-count">
              {envelope.receipt.quorumCount}
            </dd>
          </div>
          <div>
            <dt className="text-on-surface-variant">Payload Compacto</dt>
            <dd className="font-mono text-on-surface" data-testid="replication-payload-bytes">
              {envelope.encodedReceipt.byteLength} bytes
            </dd>
          </div>
          <div>
            <dt className="text-on-surface-variant">Tamanho da Transação Solana</dt>
            <dd className="font-mono text-on-surface" data-testid="replication-tx-bytes">
              {envelope.serializedBytes} / {MAX_SOLANA_PACKET_BYTES} bytes
            </dd>
          </div>
        </dl>
      ) : null}
    </section>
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
  replicationEnvelope?: ReplicationAnchorEnvelope | null;
  replicationError?: Error | null;
}

export function AppRoutes({
  recoveryStateOverride,
  replicationEnvelope,
  replicationError,
}: AppRoutesProps = {}) {
  return (
    <>
      <Routes>
        <Route element={<AppShell recoveryStateOverride={recoveryStateOverride} />}>
          <Route path="/" element={<CreatorRedirect />} />
          <Route path="/creator" element={<CreatorDashboard />} />
          {LAZY_ROUTES.map(({ path, label, Component }) => (
            <Route
              key={path}
              path={path}
              element={
                <Suspense
                  fallback={<RouteLoadingFallback label={formatRouteLoadingLabel(label)} />}
                >
                  <Component />
                </Suspense>
              }
            />
          ))}
          <Route path="*" element={<CreatorRedirect />} />
        </Route>
      </Routes>
      {replicationEnvelope || replicationError ? (
        <div className="mx-auto max-w-5xl px-4 pb-6">
          <ReplicationAnchorReceiptPanel envelope={replicationEnvelope} error={replicationError} />
        </div>
      ) : null}
    </>
  );
}

export interface AppProps {
  replicationEnvelope?: ReplicationAnchorEnvelope | null;
  replicationError?: Error | null;
}

function App({ replicationEnvelope, replicationError }: AppProps = {}) {
  return (
    <ThemeProvider defaultTheme="dark">
      <BrowserRouter>
        <SolanaProvider>
          <AppRoutes
            replicationEnvelope={replicationEnvelope}
            replicationError={replicationError}
          />
        </SolanaProvider>
      </BrowserRouter>
    </ThemeProvider>
  );
}

export default App;
