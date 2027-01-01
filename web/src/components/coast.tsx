import { memo } from 'react'

// The lamp is at 75% of the viewBox. Keep it anchored as the coast is cropped
// for narrow screens. The same drawing is recolored for the night palette.
export const Coast = memo(function Coast({ lit }: { lit: boolean }) {
  return <div className="coast" aria-hidden="true">
    <svg viewBox="0 0 1600 360" focusable="false">
      <defs>
        <linearGradient id="sky" x2="0" y2="1">
          <stop stopColor="var(--sky)" />
          <stop offset="1" stopColor="var(--horizon)" />
        </linearGradient>
        <linearGradient id="water" x2=".1" y2="1">
          <stop stopColor="var(--deep)" />
          <stop offset=".43" stopColor="var(--tide)" />
          <stop offset="1" stopColor="var(--horizon)" />
        </linearGradient>
        <linearGradient id="cliff" x2=".35" y2="1">
          <stop stopColor="var(--slate)" />
          <stop offset="1" stopColor="var(--slate)" />
        </linearGradient>
        <linearGradient id="lawn" x2=".2" y2="1">
          <stop stopColor="var(--leaf)" />
          <stop offset=".4" stopColor="var(--leaf)" />
          <stop offset="1" stopColor="var(--grass)" />
        </linearGradient>
        <linearGradient id="tower">
          <stop stopColor="var(--sun)" />
          <stop offset=".45" stopColor="var(--foam)" />
          <stop offset="1" stopColor="var(--term-fg)" />
        </linearGradient>
        <linearGradient id="stripe">
          <stop stopColor="var(--term-warn)" />
          <stop offset=".35" stopColor="var(--roof)" />
          <stop offset="1" stopColor="var(--roof)" />
        </linearGradient>
        <radialGradient id="glow">
          <stop stopColor="var(--foam)" />
          <stop offset=".24" stopColor="var(--sun)" stopOpacity=".95" />
          <stop offset="1" stopColor="var(--term-warn)" stopOpacity="0" />
        </radialGradient>
        <linearGradient id="beam">
          <stop stopColor="var(--sun)" stopOpacity="0" />
          <stop offset=".52" stopColor="var(--sun)" />
          <stop offset="1" stopColor="var(--sun)" stopOpacity="0" />
        </linearGradient>
        <g id="bloom" strokeLinecap="round">
          <path stroke="var(--grass)" strokeWidth="1.2" d="M0 0l-1-5m4 7 2-4m9 0v-5m4 4 2-2" />
          <path stroke="var(--sun)" strokeWidth="3" d="M-1-5h0M5-2h0M20-5h0" />
          <path stroke="var(--term-warn)" strokeWidth="3" d="M14-7h0" />
        </g>
        <path id="cloud" d="M0 0q8-10 34-12 4-13 28-10 16-30 46-20 30-62 91-48 44 7 53 50 34-10 58 21 32-2 51 7l56 9z" />
        <path id="bird" d="M-12 0Q-6-2 0 5 2 0 11-3 3-2 0 1-6-3-12 0" />
        <g id="pine">
          <path fill="var(--pine)" d="M-1-60h3v61h-3z" />
          <path fill="var(--grass)" d="M0-82q10 24 9 39 7 26 1 31L0-8q-15 1-12-24z" />
          <path fill="var(--pine)" d="M0-82l8 30-2-1q11 45-6 45l-4-14 6-7-3-4 4-12z" />
          <path fill="var(--leaf)" d="M0-82l-2 27-5 11 2 2-7 14q0-19 12-54" />
        </g>
        <g id="sail">
          <path fill="var(--tide)" opacity=".65" d="M-30 1h56l-14 2h-34zM-14 6h18l-10 1z" />
          <path fill="var(--rock)" d="M-24-5h43l-6 5h-28zM2-6v-49h1v49z" />
          <path fill="var(--foam)" d="M0-51V-9h-22zM5-41l14 31H5z" />
          <path fill="var(--term-fg)" d="M0-51l-15 42h-7zM5-41l14 31h-5z" />
          <path fill="var(--roof)" d="M2-56l-9 3 9 1zM-24-5h43l-3 2h-36z" />
        </g>
        <g id="spark" fill="var(--foam)">
          <path d="M0-6q0 6 8 6-8 0-8 6 0-6-8-6 8 0 8-6" />
        </g>
      </defs>
      <path fill="url(#sky)" d="M-2500 0h6600v209h-6600z" />
      <g className="stars" fill="var(--foam)">
        <g className="moon">
          <circle cx="930" cy="93" r="26" fill="var(--sun)" />
          <circle cx="930" cy="93" r="42" opacity=".07" />
          <circle cx="930" cy="93" r="62" opacity=".05" />
        </g>
        <path stroke="var(--foam)" strokeLinecap="round" strokeWidth="2" d="M781 64h0m53 54h0m-9-86h0m212 48h0m77 49h0m-57-101h0m255 23h0m42 65h0m61-89h0m79 52h0m88-42h0m-870 43h0" />
        <use href="#spark" x="1101" y="54" /><use href="#spark" x="1429" y="72" />
        <use href="#spark" x="858" y="91" /><use href="#spark" x="1288" y="107" />
      </g>
      <g fill="var(--foam)" className="clouds">
        <use href="#cloud" transform="translate(650 89) scale(.6 .4)" opacity=".52" />
        <use href="#cloud" transform="translate(906 142) scale(.68 .53)" opacity=".9" />
        <use href="#cloud" transform="translate(1284 86) scale(1.16 .82)" opacity=".86" />
        <use href="#cloud" transform="translate(1260 104) scale(.7 .25)" opacity=".6" />
        <use href="#cloud" transform="translate(442 155) scale(1.08 .8)" opacity=".95" />
        <path d="M1062 108q45-6 98 0zM821 48q31-5 75 0zM1309 94q128-4 260-2zM972 149q65-4 109-1z" />
      </g>
      <g fill="var(--ridge)">
        <path opacity=".36" d="M220 207l150-41 145 13 54-20 57 13 76-22 22 1 19-6 39 11 25 18 47 6 60-16 36 3 17-6 23 3 24 9 97 15 69-17 80 17 42-28 35-4 70-33 31 8 28-8 90 5 45-33 79 25 65 38v56H220z" />
        <path opacity=".51" d="M506 207l78-42 72 22 36-7 61 3 43-12 46 13 43-4 69 15 25-4 82-18 56-4 76 14 93-2 46-7 106-30 45 12 15-1 89-32 118 57v28z" />
        <path d="M400 207v-12l131-36 36 14 54 5 35 9 83 6 31 6 100 5 57 4zm537 1 47-8 29-1 32-9 78-6 36 6 132-16 115 4 53-8 72-8 120-3 130 49z" />
      </g>
      <path fill="url(#water)" d="M-2500 206h6600v280h-6600z" />
      <g fill="var(--foam)">
        <path opacity=".68" d="M432 208h545l-140 2 93 1-319 1zm252 15h137l-18 1h-46zm-79 25 163-1-63 3zm208-17h45l-13 2zm85-18h140l-44 1zm-37 12h57l-20 1zm56 17 94-1-63 2zm-166 19h110l-59 2zm-45 15h190l-64 2zm230-2h155l-38 3z" />
        <path opacity=".55" d="M452 236q195 6 246 0t93 2l-35 2 84 2q-356-3-412 4zm347 44 81-16 238-22-55 22-93 17z" />
        <path d="M691 221h38l-11 1zm237 8h26l-11 1zm-202 26h64l-26 1zm98-7h37l-26 1zm40 5h57l-12 2zm89 6h22l-11 1z" />
        <use href="#spark" x="897" y="236" /><use href="#spark" x="714" y="243" />
      </g>
      <g className="shore">
        <use href="#sail" transform="translate(805 239) scale(.86)" />
        <use href="#sail" transform="translate(963 218) scale(-.37 .37)" />
        <path fill="var(--pine)" d="M979 259l27-21 37 3 65-47 191-6 83-37 87 15 49-28q126-48 230-26t154-18l150-10 2100 32v210z" />
        <path fill="url(#cliff)" d="M970 261l29-20 42-5 13-16 37-14 75-16 171-19 149 22 173-11 11 132-518 3-21-34-61-8-9-10z" />
        <path fill="var(--ridge)" d="M971 261l31-21 46-6-15 9-11-1-13 21-6-11zm80-36 42-17-25 44-14 7 1-20-17 21zm56-10 26-6-16 32 6 23-13 5-6-20-13 7z" />
        <path fill="var(--rock)" d="M1009 264l15-20 9-2-1 14 20-19-7 25 21-6 14-20-1 21 14-6-7 19 36-9 26-50 43-1 144 83-196 22-22-35-62-6z" />
        <use href="#pine" transform="translate(1100 200) scale(.42)" />
        <use href="#pine" transform="translate(1111 200) scale(.56)" />
        <use href="#pine" transform="translate(1122 197) scale(.37)" />
        <use href="#pine" transform="translate(1302 193) scale(.86)" />
        <use href="#pine" transform="translate(1286 194) scale(.55)" />
        <use href="#pine" transform="translate(1320 191) scale(.65)" />
        <path fill="url(#lawn)" d="M1028 239q56-49 132-54 108-8 182 1 167-53 282-39v158h-389l-89-77-67-7z" />
        <path fill="var(--grass)" d="M1039 232q71-37 155-35l120-7 29 17-108 18-49-11-77 7-28-4z" />
        <path fill="var(--leaf)" d="M1139 211q165-19 235-18l176 8-116 41-200 31z" />
        <path fill="var(--sun)" d="M1201 191q130 2 27 22c-87 17 76 10 189 57l-74 7c-152-57-212-49-126-66q91-17-16-18z" />
        <path fill="var(--pine)" opacity=".47" d="M1173 190l34 8 84-2-43-12z" />
        <g transform="translate(1200 0)">
          <path fill="var(--rock)" d="M-28 194l2-9h51l3 9q-28 5-56 0" />
          <path fill="url(#tower)" d="M-14 95h28l10 94q-24 5-48 0z" />
          <path fill="url(#stripe)" d="M-18 135l2-19q15 3 32 0l2 19q-18 4-36 0M-22 171l2-19q21 4 40 0l2 19q-22 4-44 0" />
          <path fill="var(--slate)" opacity=".23" d="M5 96l2 94 17-1-10-94zM-15 94h29l1 11-29-4z" />
          <path fill="var(--rock)" d="M-6 194v-13a5 5 0 0 1 10 0v13zm-1-50a2 2 0 0 1 4 0v6h-4zm3-37a2 2 0 0 1 4 0v5h-4zM-24 88h48l-1 5-8 5h-30l-8-5z" />
          <path fill="url(#stripe)" d="M-14 88V76h28v12z" />
          <path fill="var(--rock)" d="M-15 77V59h30v18z" />
          <path fill="var(--term-fg)" d="M-12 61h24v13h-24z" />
          <path fill="url(#stripe)" d="M-21 58q16-7 19-16h4q3 9 19 16v2h-42z" />
          <path fill="var(--rock)" d="M-21 58h42v2h-42zM-2 41l2-14 2 14z" />
          <circle cy="42" r="3" fill="var(--rock)" />
          <path fill="none" stroke="var(--rock)" strokeWidth="1.4" d="M-22 88V78h44v10m-37 0V78m7 10V78m8 10V78m8 10V78m7 10V78m-21-4V60M6 74V60" />
          <path stroke="var(--warning)" strokeWidth="2" d="M-24 88h48" />
        </g>
        <path fill="var(--sun)" d="M1226 189v-22l14-12 27 16v19z" />
        <path fill="var(--ridge)" d="M1249 170h29v20h-29z" />
        <path fill="var(--roof)" d="M1221 171l16-18h29l16 18h-33l-12-13-12 13z" />
        <path fill="var(--warning)" d="M1237 153h29l12 13h-27z" />
        <path fill="var(--rock)" d="M1256 157v-9h5v9zm-23 33v-13h8v13zm19-16h5v8h-5zm10 0h5v8h-5zm10 0h5v8h-5z" />
        <path fill="var(--grass)" d="M1281 200q29-25 86-31 46-15 185-48 74-18 213 74l-303 13z" />
        <use href="#pine" transform="translate(1420 180) scale(.62)" />
        <use href="#pine" transform="translate(1434 182) scale(.91)" />
        <use href="#pine" transform="translate(1454 182) scale(1.21)" />
        <path fill="var(--pine)" d="M1285 224q82-51 148-43 69-23 186-38 215-27 345 5t344-22h2000v192H1413z" />
        <use href="#pine" transform="translate(1617 182) scale(1.25)" />
        <use href="#pine" transform="translate(1642 182) scale(1.66)" />
        <use href="#pine" transform="translate(1665 182) scale(1.06)" />
        <path fill="url(#lawn)" d="M1340 257q164-86 401-98t586 42l2050-4v120H1370z" />
        <use href="#bloom" transform="translate(1154 227) scale(.74)" />
        <use href="#bloom" transform="translate(1178 220) scale(.48)" />
        <use href="#bloom" transform="translate(1277 214) scale(.6)" />
        <use href="#bloom" transform="translate(1254 222) scale(.45)" />
        <use href="#bloom" transform="translate(1525 210) rotate(-11)" />
        <use href="#bloom" transform="translate(1552 202) scale(.66)" />
        <path fill="var(--pine)" d="M1100 280q8-21 29-24 3-29 31-15 32-2 54 41zm199 9q-22-44 20-52 24-42 66-24 10-15 29 4 27-4 35 15 47-16 97 40z" />
        <path fill="var(--leaf)" d="M1126 261q5-36 34-20l-13 1 1 5zm193-24q22-45 66-24l-25 4-2 6-12 1z" />
        <path fill="var(--rock)" d="M1342 270q39-48 68-40 52-26 92 4 75-41 166-22 137-32 189-5t166-26l310-20 2200 85v130H1342z" />
        <path fill="var(--rock)" d="M1094 273l56 18 135 4 33-27 50-10v119h-137l-16-14 8-9-33-11-5 6-34-21 4-12-22-13z" />
        <path fill="var(--slate)" d="M1121 290l61 5-11 16 3 18-16-17 2-15zm47 26 66-14-10 27-17-14-21 5-7 10zm81 49 18-42 27-20 49 2-17 13-35 8-11 22z" />
        <path fill="var(--rock)" d="M1176 338l6-24 42-11-18 9-21 10zm19 8 34-12-14 9 31 4-12 8 20 11zm174-50-53 41-14 23h69z" />
        <path fill="var(--term-fg)" d="M1080 324l74 4 25 15-26-9-41-2 15-2zm96 24 18-3 34 13-33-7-48-2z" />
        <path fill="var(--foam)" opacity=".84" d="M886 263l91-3 53 3-62 1 24 2-62 2 21-4zm35 14 58-2 70 2 13-3 24 2-25 3 54 3-67 1-11-3zM702 290l275-4-155 7 46 2-244 3z" />
      </g>
      {lit && <g className="beacon">
        <path fill="url(#beam)" opacity=".43" d="M1200 66L765 0v87l435-17 378 49V29z" />
        <circle cx="1200" cy="68" r="30" fill="url(#glow)" />
        <circle cx="1200" cy="68" r="5" fill="var(--foam)" />
        <g fill="none" stroke="var(--foam)" strokeWidth="1.7" strokeLinecap="round">
          <path d="M1166 52q-9 16 0 32m68-32q9 16 0 32" opacity=".92" />
          <path d="M1154 45q-13 23 0 46m92-46q13 23 0 46" opacity=".64" />
        </g>
      </g>}
      <g fill="var(--gull)">
        <use href="#bird" transform="translate(896 97) rotate(13) scale(.8)" />
        <use href="#bird" transform="translate(848 118) rotate(-14) scale(1.17)" />
        <use href="#bird" transform="translate(924 123) rotate(-6) scale(.56)" />
        <use href="#bird" transform="translate(1092 96) rotate(-12) scale(.55)" />
      </g>
    </svg>
  </div>
})
