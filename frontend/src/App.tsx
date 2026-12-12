import { BrowserRouter, Navigate, Route, Routes } from 'react-router-dom';
import AppShell from './components/AppShell';
import { ArkheWorkspaceProvider } from './context/ArkheWorkspaceContext';
import CreatorDashboard from './pages/CreatorDashboard';
import FullstackArchitecture from './pages/FullstackArchitecture';
import ProvenanceWormgraph from './pages/ProvenanceWormgraph';
import RoyaltiesSolanaBlinks from './pages/RoyaltiesSolanaBlinks';
import WorkRegistrationC2Pa from './pages/WorkRegistrationC2Pa';
import WebGPUBenchmarkPage from './ui/pages/WebGPUBenchmarkPage';

function App() {
  return (
    <ArkheWorkspaceProvider>
      <BrowserRouter>
        <Routes>
          <Route element={<AppShell />}>
            <Route path="/" element={<Navigate to="/creator" replace />} />
            <Route path="/creator" element={<CreatorDashboard />} />
            <Route path="/registration" element={<WorkRegistrationC2Pa />} />
            <Route path="/wormgraph" element={<ProvenanceWormgraph />} />
            <Route path="/royalties" element={<RoyaltiesSolanaBlinks />} />
            <Route path="/architecture" element={<FullstackArchitecture />} />
            <Route path="/benchmark" element={<WebGPUBenchmarkPage />} />
            <Route path="*" element={<Navigate to="/creator" replace />} />
          </Route>
        </Routes>
      </BrowserRouter>
    </ArkheWorkspaceProvider>
  );
}

export default App;
