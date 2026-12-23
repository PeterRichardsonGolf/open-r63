# A mesh of our own in SmartTarget

How a static mesh made by a script of ours gets into `SmartTarget.u`, found while making the backup irons' side rail (2026-12-22/23). Checked with the 1.60 compile set under `mods-src/smart-target/build.sh`, and in the game.

## The way in

The UnrealScript compiler (`UCC.exe make`) runs the `#exec` lines of a class before it compiles the class. Two of them are enough:

```
#exec TEXTURE IMPORT NAME=SideRailSkin FILE=..\SmartTarget\Textures\SideRailSkin.dds MIPS=Off
#exec NEW StaticMesh FILE=..\SmartTarget\StaticMeshes\SideRailAKM.ase NAME=SideRailAKM
```

The mesh is then an object of the package: `StaticMesh'SideRailAKM'` in the default properties. No editor and no other tool is needed, and `build.sh` copies the `StaticMeshes` folder beside `Classes` and `Textures`.

The texture's line comes first: the importer looks the texture up among those already loaded (read in the importer's code; the other order was not tried).

A `.dds` with all its smaller copies keeps them, with or without `MIPS=Off`: all nine levels in the package were the file's bytes. The file must be DXT5. The compiler also takes a DXT1 file without a word, but the package then calls the data DXT5, and the game showed coloured spots in the lower half of the picture. Both were seen: the format in the package, the spots in the game.

## The ASE file

The importer reads the ASCII scene format. `tools/gen-side-rail.py` writes the few parts it needs: one material, one object with vertices, faces, texture vertices and texture faces.

How we know: "compared" means the ASE file's numbers against the vertices, normals and texture places in the compiled package. "Code" means read in the importer's machine code and not tried by us.

| What | How the importer takes it | How we know |
|---|---|---|
| Axes | X is turned round (multiplied by -1); Y and Z stay. The faces are turned with it, so the script writes -X and leaves the order of each face's points as it is. | Compared. With the points' order turned round as well, the rail was inside out in the game. |
| Texture places | V is taken as 1 - V. | Compared: the corners match with V turned, none matches without. |
| Material | The bitmap's name after the last backslash, less its last four letters (`.bmp`), is the texture's name. | The rule: code. The result: the mesh's material in the package is our texture, and the game shows it. |
| Smoothing | Faces that share a smoothing group get one normal where they meet. An edge that shall stay an edge needs different groups on its two sides. | Compared: normals lay between two faces of one group; with a group for each direction they stand upright on their faces (all but 3 of 920 vertices). |
| Collision | An object whose name contains `MCDCX` becomes the collision hull. Ours has none: the rail is only seen. | Code only. |
| Facing | Triangles are seen from the side where their points run clockwise. | Compared with a mesh of the 2.6 pack, and seen in the game (the rail inside out, then right). |

## The trap

The importer takes a material only when its diffuse map has the two tiling lines after the bitmap:

```
*BITMAP "\SideRailSkin.bmp"
*UVW_U_TILING 1.0000
*UVW_V_TILING 1.0000
```

Without them the mesh has faces and no material, and the compiler ends with a general protection fault in `UStaticMesh::Build` instead of a message. Seen: the same file crashed the compiler without the lines and was imported with them.

## Size

A mesh takes about 275 bytes of package for each triangle, because the source triangles are stored beside the vertices that are drawn. The two rails (518 and 446 triangles) add about 264 KB and their texture (256 x 256, DXT5 with its smaller copies) 87 KB.
