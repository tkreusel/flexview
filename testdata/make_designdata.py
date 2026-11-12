"""Write the DesignData test files from 1a0m.pdb (numpy only).

flexcraft (github.com/mjendrusch/flexcraft) saves `DesignData` as
`np.savez_compressed(path, **data)`. The keys and dtypes here follow
`flexcraft.utils.io.data_from_protein` (one design) and the Bindome layout
(`bindome/PIPELINE.md`: B designs stacked along the residue axis, chain 0
the target, `batch_index` all zero, `tie_index` = tile(arange(L), B), as
`tie_homomer` writes it). Atom order is AlphaFold's atom14.

    python testdata/make_designdata.py
"""
import os

import numpy as np

HERE = os.path.dirname(os.path.abspath(__file__))
AF2_CODE = "ARNDCQEGHILKMFPSTWYV"
THREE = dict(A="ALA", R="ARG", N="ASN", D="ASP", C="CYS", Q="GLN", E="GLU", G="GLY",
             H="HIS", I="ILE", L="LEU", K="LYS", M="MET", F="PHE", P="PRO", S="SER",
             T="THR", W="TRP", Y="TYR", V="VAL")
ATOM14 = {
    "ALA": "N CA C O CB", "ARG": "N CA C O CB CG CD NE CZ NH1 NH2",
    "ASN": "N CA C O CB CG OD1 ND2", "ASP": "N CA C O CB CG OD1 OD2",
    "CYS": "N CA C O CB SG", "GLN": "N CA C O CB CG CD OE1 NE2",
    "GLU": "N CA C O CB CG CD OE1 OE2", "GLY": "N CA C O",
    "HIS": "N CA C O CB CG ND1 CD2 CE1 NE2", "ILE": "N CA C O CB CG1 CG2 CD1",
    "LEU": "N CA C O CB CG CD1 CD2", "LYS": "N CA C O CB CG CD CE NZ",
    "MET": "N CA C O CB CG SD CE", "PHE": "N CA C O CB CG CD1 CD2 CE1 CE2 CZ",
    "PRO": "N CA C O CB CG CD", "SER": "N CA C O CB OG", "THR": "N CA C O CB OG1 CG2",
    "TRP": "N CA C O CB CG CD1 CD2 NE1 CE2 CE3 CZ2 CZ3 CH2",
    "TYR": "N CA C O CB CG CD1 CD2 CE1 CE2 CZ OH", "VAL": "N CA C O CB CG1 CG2",
}
CODE_OF = {three: AF2_CODE.index(one) for one, three in THREE.items()}


def read_pdb(path):
    """Standard amino acids of a PDB file as data_from_protein would hold them."""
    residues = {}  # (chain, number) -> (name, {atom: (xyz, b)})
    order = []
    for line in open(path):
        if not line.startswith("ATOM") or line[16] not in " A":
            continue
        name = line[17:20]
        if name not in CODE_OF:
            continue
        key = (line[21], int(line[22:26]))
        if key not in residues:
            residues[key] = (name, {})
            order.append(key)
        xyz = [float(line[30:38]), float(line[38:46]), float(line[46:54])]
        residues[key][1][line[12:16].strip()] = (xyz, float(line[60:66]))
    chains = sorted({c for c, _ in order})
    n = len(order)
    out = dict(
        aa=np.zeros(n, np.int64),
        atom_positions=np.zeros((n, 14, 3), np.float32),
        atom_mask=np.zeros((n, 14), np.float32),
        residue_index=np.zeros(n, np.int64),
        chain_index=np.zeros(n, np.int64),
    )
    plddt = np.zeros(n, np.float32)
    for i, key in enumerate(order):
        name, atoms = residues[key]
        out["aa"][i] = CODE_OF[name]
        out["residue_index"][i] = key[1]
        out["chain_index"][i] = chains.index(key[0])
        for k, atom in enumerate(ATOM14[name].split()):
            if atom in atoms:
                out["atom_positions"][i, k] = atoms[atom][0]
                out["atom_mask"][i, k] = 1.0
        plddt[i] = atoms["CA"][1] if "CA" in atoms else 0.0
    out["batch_index"] = np.zeros_like(out["chain_index"])
    out["tie_index"] = np.arange(n, dtype=np.int32)
    out["tie_weights"] = np.ones(n, np.float32)
    out["mask"] = out["atom_mask"].any(axis=1)
    out["plddt"] = plddt
    return out


def main():
    one = read_pdb(os.path.join(HERE, "1a0m.pdb"))
    np.savez_compressed(os.path.join(HERE, "designdata_1a0m.npz"), **one)

    # Bindome layout: 3 designs of (target chain 0 + binder chain 1), each
    # shifted 30 A along x. Design 2's binder is blank (aa 20, backbone and
    # CB only); design 3's last residue is padding (mask False).
    n, designs = len(one["aa"]), []
    for k in range(3):
        d = {key: value.copy() for key, value in one.items()}
        d["atom_positions"] += np.array([30.0 * k, 0, 0], np.float32) * d["atom_mask"][..., None]
        binder = d["chain_index"] == 1
        if k == 1:
            d["aa"][binder] = 20
            d["atom_mask"][binder, 5:] = 0.0
            d["atom_positions"][binder, 5:] = 0.0
        if k == 2:
            d["mask"][-1] = False
        designs.append(d)
    stacked = {key: np.concatenate([d[key] for d in designs]) for key in one}
    stacked["tie_index"] = np.tile(np.arange(n, dtype=np.int32), 3)
    stacked["tie_weights"] = stacked["tie_weights"] / 3
    np.savez_compressed(os.path.join(HERE, "designdata_stacked.npz"), **stacked)

    # Batched: a leading design axis on every per-residue array.
    batched = {key: np.stack([d[key] for d in designs[:2]]) for key in one}
    np.savez_compressed(os.path.join(HERE, "designdata_batched.npz"), **batched)

    # Not DesignData: a contact profile, as boltz_distogram_bias writes.
    np.savez_compressed(os.path.join(HERE, "profile.npz"),
                        res_ids=np.arange(n), boltz_mean=np.zeros(n, np.float32),
                        sequence=np.array("A" * n))


if __name__ == "__main__":
    main()
