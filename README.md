<div align="center">

[ <img src="branding/misc/logo-bg.svg" alt="UZDoom Icon" style="height: 8em; width: 100%" /> ][repo]

</div>

## Welcome to UZDoom-RS!

**UZDoom-RS** is a UZDoom fork made in Rust.

## 📄 Legal

UZDoom-RS is licensed under the **GNU General Public License (GPL) version 3 or any later version (GPLv3+)**.

This program is distributed in the hope that it will be useful, but **WITHOUT ANY WARRANTY**. See the GNU General Public License for more details.

You can view the full license text here: <https://www.gnu.org/licenses/>

**Copyrights:**
* Copyright 1993-1996 id Software
* Copyright 1999-2016 Marisa Heit
* Copyright 2002-2016 Christoph Oelckers
* Copyright 2017-2025 GZDoom Maintainers and Contributors
* Copyright 2025-2026 UZDoom Maintainers and Contributors

### 🛠️ Building UZDoom-RS

To build UZDoom-RS from source, follow the instructions below.

**Windows Requisites**
Make sure you have Python3, CMake and Microsoft Visual Studio Community installed (only 2019 and above are officially supported).
Visual Studio will need the "Desktop development with C++" workflow enabled.
You can install python by running in a terminal `winget install python3`

**CMake GUI**
1.	Open CMake GUI and, for the source code option, select the folder containing the source.
	For the build destination option, select the same folder and add `/build` to the end of it.
	
2.	Press the Configure button. When asked if you'd like to create the build folder, select yes.
	You will then be prompted which version of Visual Studio you'd like to use.
	Select the one you have downloaded and press Finish. If configured correctly, you should see no error messages at the bottom of the console.
	
3.	Click Generate. You will now have the solution available inside your folder containing the source.

4.	Go into the build folder CMake created and open the Visual Studio solution (UZDoom.sln). By default it will have the Debug build ready to compile.
	In the top, select the drop down where it says Debug and change this to RelWithDebInfo.
	
5.	Under the Build menu, select Build Solution. If compiled correctly, there should be no errors at the bottom of the console.