import React from "react";

export const BrandSeal: React.FC<{ className?: string }> = ({ className = "w-7 h-7" }) => (
  <svg
    viewBox="0 0 36 36"
    fill="none"
    xmlns="http://www.w3.org/2000/svg"
    className={className}
    aria-hidden="true"
  >
    {/* Scalloped wax seal outer rim */}
    <path
      d="M18 2.4C20.3 2.4 21.9 3.7 23.8 4.1C25.8 4.6 28.2 4.3 29.8 6.1C31.4 7.9 31.1 10.2 31.6 12.2C32.1 14.2 33.6 15.8 33.6 18C33.6 20.2 32.1 21.8 31.6 23.8C31.1 25.8 31.4 28.1 29.8 29.9C28.2 31.7 25.8 31.4 23.8 31.9C21.9 32.3 20.3 33.6 18 33.6C15.7 33.6 14.1 32.3 12.2 31.9C10.2 31.4 7.8 31.7 6.2 29.9C4.6 28.1 4.9 25.8 4.4 23.8C3.9 21.8 2.4 20.2 2.4 18C2.4 15.8 3.9 14.2 4.4 12.2C4.9 10.2 4.6 7.9 6.2 6.1C7.8 4.3 10.2 4.6 12.2 4.1C14.1 3.7 15.7 2.4 18 2.4Z"
      fill="currentColor"
      fillOpacity="0.18"
      stroke="#E6C27A"
      strokeOpacity="0.88"
      strokeWidth="1.25"
    />
    {/* Recessed inner bevel ring */}
    <circle
      cx="18"
      cy="18"
      r="10.8"
      stroke="#E6C27A"
      strokeOpacity="0.72"
      strokeWidth="1.05"
    />
    {/* Classical Serif C */}
    <path
      d="M22.8 13.4V11.3C21.4 10.7 19.8 10.4 18.2 10.4C13.7 10.4 10.7 13.6 10.7 18C10.7 22.4 13.8 25.6 18.2 25.6C20.5 25.6 22.4 24.7 23.6 23.1L22.3 21.9C21.3 23.1 19.9 23.8 18.4 23.8C15.1 23.8 13.1 21.4 13.1 18C13.1 14.5 15.2 12.1 18.4 12.1C19.9 12.1 21.2 12.7 22 13.7L22.8 13.4Z"
      fill="#F7DFAC"
    />
  </svg>
);
