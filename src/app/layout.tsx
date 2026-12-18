import type { Metadata, Viewport } from 'next';
import './globals.css';

export const metadata: Metadata = {
  title: 'Diagrams — Force-directed technical diagrams',
  description:
    'Draw infrastructure, network, security, and ML architecture diagrams in D2 with a live Rust/WebAssembly force layout and obstacle-aware router.',
  icons: { icon: '/favicon.svg' },
};

export const viewport: Viewport = {
  width: 'device-width',
  initialScale: 1,
  themeColor: [
    { media: '(prefers-color-scheme: light)', color: '#FBF8FC' },
    { media: '(prefers-color-scheme: dark)', color: '#161117' },
  ],
};

export default function RootLayout({ children }: { children: React.ReactNode }) {
  return (
    <html lang="en">
      <body>{children}</body>
    </html>
  );
}
