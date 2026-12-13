import { BrowserRouter, Routes, Route, Navigate } from 'react-router-dom';
import { ThemeProvider } from '@arkhe/ui/shell';
import { SolanaProvider } from './solana/SolanaProvider';
import { AppShell } from './components/AppShell';
import CreatorDashboard from './pages/CreatorDashboard';
import FullstackArchitecture from './pages/FullstackArchitecture';
import ProvenanceWormgraph from './pages/ProvenanceWormgraph';
import RoyaltiesSolanaBlinks from './pages/RoyaltiesSolanaBlinks';
import WorkRegistrationC2Pa from './pages/WorkRegistrationC2Pa';
import WebGPUBenchmarkPage from './ui/pages/WebGPUBenchmarkPage';

function App() {
  return (
    <ThemeProvider defaultTheme="dark">
      <SolanaProvider>
        <BrowserRouter>
          <Routes>
            <Route element={<AppShell />}>
              <Route path="/" element={<Navigate to="/creator" replace />} />
              <Route path="/creator" element={<CreatorDashboard />} />
              <Route path="/architecture" element={<FullstackArchitecture />} />
              <Route path="/wormgraph" element={<ProvenanceWormgraph />} />
              <Route path="/royalties" element={<RoyaltiesSolanaBlinks />} />
              <Route path="/registration" element={<WorkRegistrationC2Pa />} />
              <Route path="/benchmark" element={<WebGPUBenchmarkPage />} />
              <Route path="*" element={<Navigate to="/creator" replace />} />
            </Route>
          </Routes>
        </BrowserRouter>
      </SolanaProvider>
    </ThemeProvider>
  );
}

export default App;
