import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import '../../styles.css';
import { OverlayHudApp } from './OverlayHudApp';

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <OverlayHudApp />
  </StrictMode>
);
