import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import '../../styles.css';
import { CommandPillApp } from './CommandPillApp';

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <CommandPillApp />
  </StrictMode>
);
